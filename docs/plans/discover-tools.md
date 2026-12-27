# Discover and use tools

A tool can be available throughout a conversation and still require approval
for a particular call. Listing a tool never grants permission to execute it.
The surface that receives the request owns that decision at runtime.

We agreed on the responsibilities below. The current implementation still
uses a public `ToolRegistry`. Switch all callers to the new contracts in one change.
Do not migrate stored conversations or add compatibility code for old tool
APIs or event formats. The Rust signatures below are proposed.

## Responsibilities

- **ToolDefinition** describes a capability, its input and output schemas,
  and the scopes it requires.
- **Tool** extends `ToolDefinition` with the ability to execute the operation.
- **Toolset** is an immutable collection of tools with unique names. It
  supports iteration and lookup. The caller executes the selected tool.
- **ToolProvider** supplies a toolset. Each provider manages its own
  dependencies, credentials, and service lifetime.

A composite provider implements the same `ToolProvider` contract. It combines
the toolsets from its providers. A caller can use one provider or many
without changing how it discovers tools.

## Runtime authorization

Required scopes describe what a tool needs. Only the surface knows who is
calling, which grants are current, and whether the specific arguments require
additional approval. It checks each request before calling `execute`. If the
check fails or approval is pending, the surface must withhold execution.

For example, a surface may allow a shell command that reads a file and
require approval for another command that deletes it. Both requests can
resolve to the same tool in the same toolset.

The surface may filter what it lists. A toolset holds no principal, grants,
or approval state. A provider's credentials let it connect to a service.
They confer no authority on the caller.

## Two consumers of the same toolset

An MCP server maps directly onto a toolset.

| MCP operation | Surface behavior |
| --- | --- |
| `tools/list` | Iterate over the tools and translate visible definitions into MCP descriptors. |
| `tools/call` | Look up the tool by name, authorize the call, execute it, and return the result through MCP. |

The conversation surface uses the same lookup and authorization steps.
Conversation execution records the outcome as a correlated `ToolResponse`
event. The model driver reads that event on the next invocation. An MCP
server can return the result directly without creating a conversation.

Conversation execution retains the toolset it used to offer tools for a
model invocation. It resolves requests from that invocation against the
same set. Discovering again during lookup could select a different account
under the same tool name. Each request still needs a fresh authorization
decision.

## Record toolset changes

Each tool declares an opaque version, such as a constant incremented when
its behavior changes or the Git commit SHA of its configuration. A toolset
derives its version by hashing the complete definitions, including versions
and required scopes, in a canonical format sorted by tool name. Provider
order and grouping have no effect.

Before each model invocation, the worker compares the selected toolset
version with the latest `Tools` event. On change, it appends a `Tools` event
with the toolset version and all versioned definitions. Omit an initial
empty declaration and record an empty one when the last tool disappears.

Keep versions in conversation history for debugging. Model drivers omit
them from model input by default. Replay requires no discovery or execution.

## Proposed interfaces

This Rust sketch omits async and ownership details.

```rust
trait ToolDefinition {
    fn name(&self) -> &ToolName;
    fn version(&self) -> &ToolVersion;
    fn description(&self) -> &str;
    fn parameters(&self) -> &Schema;
    fn result(&self) -> &Schema;
    fn required_scopes(&self) -> &[Scope];
}

trait Tool: ToolDefinition {
    fn execute(&self, arguments: Value) -> Result<Value, OperationFailure>;
}

impl Toolset {
    pub fn version(&self) -> &ToolsetVersion { ... }
    pub fn tools(&self) -> impl Iterator<Item = &dyn Tool> { ... }
    pub fn get(&self, name: &ToolName) -> Option<&dyn Tool> { ... }
}

trait ToolProvider {
    fn tools(&self) -> Result<Toolset, DiscoveryError>;
}
```

A caller can inspect a tool's requirements before using it.

```rust
let tools = provider.tools().await?;
let tool = tools.get(name).ok_or(UnknownTool)?;
surface.authorize(tool, &arguments).await?;
let result = tool.execute(arguments).await;
```

## First implementation

1. Replace `ExecutableTool` with `Tool` extending `ToolDefinition`. Use the
   new definition contract throughout. Record the versioned definitions and
   toolset version. Keep executable objects, credentials,
   and authorization state out of the conversation.
2. Replace `ShellTools::register` with a provider that keeps one shell service
   across discoveries. A later call must be able to wait for a process or
   read output from an earlier call.
3. Replace the public registry and definition-only toolset. Compose providers
   at application startup. Allow empty discovery. Reject duplicate names
   and propagate discovery failures before offering a partial set.
4. Integrate lookup into the existing conversation flow. Preserve unknown-tool
   handling and sequential execution. Update [tools](../tools.md) and
   [architecture](../architecture.md) with the implemented boundaries.

Use the shell provider and a test provider. The MCP mapping illustrates the
contract. This change does not require an MCP server or a new policy engine.

## Verification

- Combine providers with different dependencies through the same interface.
  Check empty discovery, duplicate names, provider failure, and missing names.
- List a tool, allow one call, then revoke access. Verify that the next call
  cannot execute through the same toolset. Repeat with arguments that require
  approval and verify that the tool sees no call while approval is pending.
- Change only a tool version, then only its required scopes. Check that each
  change produces one new `Tools` event. Regrouping providers produces none.
- Change a binding between invocations without changing its versioned definition.
  Verify that each invocation uses its own binding without a redundant event.
  Remove the last tool and check the empty declaration.
- Start a shell process, discover again, and read its output. Verify that
  the conversation records the correlated response.
