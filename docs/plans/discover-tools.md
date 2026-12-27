# Discover and use tools

A tool can be available throughout a conversation and still require approval
for a particular call. Listing a tool never grants permission to execute it.
The surface that receives the request owns that decision at runtime.

This plan is implemented. The current implementation uses tool providers and
versioned toolsets; it no longer uses a public `ToolRegistry`. Stored
conversations are not migrated and no compatibility code exists for the old
tool APIs or event formats. One refinement was agreed after this plan was
merged: versioning is a provider responsibility. `ToolDefinition` has no
`version()`, individual tools have no version management, and the toolset
derives its version deterministically from the complete definitions and the
available provider provenance. The serialized `ToolDefinition` also
intentionally conforms to the MCP `Tool` schema, making the definition the
canonical exchange shape with MCP while model drivers retain translation
responsibility. The interfaces below are the implemented Rust contracts.
This change adds no authorization framework and no MCP server, client, or
transport; both remain design constraints preserved by the contract.

## Responsibilities

- **ToolDefinition** describes a capability and its input and output schemas.
  This change adds no required-scopes field; authorization remains a
  surface-level decision, as described below.
- **Tool** extends `ToolDefinition` with the ability to execute the operation.
- **Toolset** is an immutable collection of tools with unique names. It
  supports iteration and lookup. The caller executes the selected tool.
- **ToolProvider** supplies a toolset. Each provider manages its own
  dependencies, credentials, and service lifetime.

A composite provider implements the same `ToolProvider` contract. It combines
the toolsets from its providers. A caller can use one provider or many
without changing how it discovers tools.

## Runtime authorization

Only the surface knows who is calling, which grants are current, and whether
the specific arguments require additional approval. It checks each request
before calling `execute`. If the check fails or approval is pending, the
surface must withhold execution. Required scopes are one way a tool could
describe its needs for that decision; implementing them is not part of this
change.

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

Versioning is a provider responsibility. Individual tools carry no version. A
provider supplies implementation provenance where available, such as a build
SHA, a configuration commit SHA, or a remote server version. The toolset
derives its version deterministically from the complete definitions and the
available provenance, hashed in a canonical format sorted by tool name.
Provider order and grouping have no effect. Composite providers preserve
constituent provenance when combining toolsets.

Before each model invocation, the worker compares the selected toolset
version with the latest `Tools` event. On change, it appends a `Tools` event
with the toolset version and all definitions. Omit an initial
empty declaration and record an empty one when the last tool disappears.

Keep versions in conversation history for debugging. Model drivers omit
them from model input by default. Replay requires no discovery or execution.

## Implemented interfaces

This Rust sketch omits async and ownership details.

```rust
// tog-context: the executable side of the contract.
pub trait ToolDefinition: Send + Sync {
    fn definition(&self) -> &tog::conversation::ToolDefinition;
}

pub trait Tool: ToolDefinition {
    fn execute(&self, arguments: Value) -> Result<Value, OperationFailure>;
}

impl Toolset {
    pub fn version(&self) -> &ToolsetVersion { ... }
    pub fn tools(&self) -> impl Iterator<Item = &dyn Tool> { ... }
    pub fn get(&self, name: &ToolName) -> Option<&dyn Tool> { ... }
}

pub trait ToolProvider {
    fn tools(&self) -> Result<Toolset, DiscoveryError>;
}
```

`tog::conversation::ToolDefinition` is the canonical exchange shape: its
serialized JSON intentionally conforms to the MCP `Tool` schema.
`inputSchema` is required and must describe a JSON object; `description` and
`outputSchema` are optional; optional and unknown MCP attributes survive
round trips; and Tog-specific extensions use namespaced `_meta` entries. The
trait exposes the full definition object so no information is lost between
providers, toolsets, and the conversation. Model drivers translate the shape
into provider-specific representations.

The implementation adds no authorization framework: the surface still owns
authorization decisions without a new policy engine, and `ToolDefinition`
carries no version, no scope list, and no executable state.

A caller can inspect a tool's requirements before using it.

```rust
let toolset = provider.tools().await?;
let tool = toolset.get(name).ok_or(UnknownTool)?;
surface.authorize(tool, &arguments).await?;
let result = tool.execute(arguments).await;
```

## Implementation

Implemented in one change:

1. Replaced `ExecutableTool` with `Tool` extending `ToolDefinition`, and the
   conversation `Tools` event now carries the derived toolset version.
   Executable objects, credentials, and authorization state stay out of the
   conversation.
2. Replaced `ShellTools::register` with `ShellToolProvider`, which keeps one
   shell service across discoveries.
3. Replaced the public registry and definition-only toolset with
   `Toolset`, `ToolProvider`, and `CompositeToolProvider`. The CLI composes
   the shell provider at startup. Empty discovery is allowed; duplicate
   names are rejected and discovery failures propagate before a partial set
   is offered.
4. Integrated lookup into the existing conversation flow. Unknown-tool
   handling and sequential execution are preserved. The session resolves
   each invocation's requests against the toolset it discovered for that
   invocation. [Tools](../tools.md) and [architecture](../architecture.md)
   describe the implemented boundaries.

The shell provider and composite-toolset tests exercise the contract. No MCP
server and no new policy engine were required.

## Verification

- Combine providers with different dependencies through the same interface:
  checked for empty discovery, duplicate names, provider failure, and missing
  names in `tog-context` and `tog-engine` tests.
- Change the toolset definitions or provenance: each change produces one new
  `Tools` event; regrouping providers produces none.
- Change a binding between invocations without changing the definitions or
  provenance: each invocation uses its own binding without a redundant event.
  Remove the last tool and check the empty declaration.
- Start a shell process, discover again, and read its output: the conversation
  records the correlated responses across discoveries.
- Tool definitions serialize to MCP `Tool` JSON and independently authored MCP
  fixtures round trip: minimal and complete definitions, optional and unknown
  attributes, namespaced `_meta`, rejected non-object input schema roots, and
  any output schema root are covered by contract tests.
- Authorization and MCP remain design constraints preserved by the contract;
  this change does not implement either.
