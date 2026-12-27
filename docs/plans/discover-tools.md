# Discover and use tools

A tool can be available throughout a conversation and still require approval
for a particular call. Listing a tool never grants permission to execute it.
The surface that receives the request owns that decision at runtime.

The initial toolset design is implemented. The `tog` crate organizes tools into two sibling
modules. `tog::toolset` depends on `tog::tool`. Neither depends on conversations
or model drivers.
`tog::tool` holds an individual tool, its MCP-conforming
`ToolDefinition`, `ToolName`, and the failure type a tool returns; `tog::toolset`
holds the `Toolset` contract, the concrete `StaticToolset`, the portable
`ToolsetDefinition`, and construction and composition. Stored conversations
are not migrated and no compatibility code exists for the old tool APIs or
event formats.

Two refinements were agreed after this plan was merged and are implemented:
the toolset version derives deterministically from the complete tool
definitions, with `ToolsetDefinition` owning the validity and version of a
collection of definitions; and the serialized `ToolDefinition` intentionally
conforms to the MCP `Tool` schema, making the definition the canonical
exchange shape with MCP while model drivers retain translation responsibility.
Individual tools carry no version, and no version attribute exists on
`ToolDefinition`. This change adds no authorization framework and no MCP
server, client, or transport; both remain design constraints preserved by the
contract. See [Future direction](#future-direction) for how discovery and
refresh, and implementation versioning, may later become explicit operations.

## Responsibilities

- **ToolDefinition** describes a capability and its input and output schemas.
  This change adds no required-scopes field; authorization remains a
  surface-level decision, as described below.
- **Tool** exposes its `ToolDefinition` and the ability to execute the
  operation. A tool is meaningful on its own: it can be defined, implemented,
  invoked, and tested without belonging to a toolset.
- **Toolset** is the contract for a collection of available capabilities:
  its `ToolsetDefinition` and lookup by name. How capabilities are stored,
  composed, and resolved is an implementation decision. The caller executes
  the selected tool.
- **StaticToolset** is the concrete toolset implementation. It stores its
  executable tools and their index privately, exposes the trait contract,
  and keeps its definition consistent with its tools for its lifetime.
- **ToolsetDefinition** owns the validity and version of a collection of tool
  definitions. It is independently constructible from portable definitions
  without executable tools, enforces unique names, and is immutable and JSON
  serializable.

Concrete implementations construct their toolsets. `StaticToolset` is built
from individual tools with `StaticToolset::try_new` and from other
`StaticToolset` values with `StaticToolset::try_combine`, so composition is a
natural part of construction; it delegates construction of its portable
definition to `ToolsetDefinition::try_new`. `ToolDefinition` owns the validity
of an individual definition: construction and deserialization enforce its
invariants, so a `ToolsetDefinition` can trust one. Consumers that need a
toolset depend on the `Toolset` contract; concrete construction sites may
depend on `StaticToolset`. A concrete tool may itself hold a reference to a
toolset — for example, discovery tools that operate against another toolset —
without special support in the `Tool` or `Toolset` contracts.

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
or approval state. Credentials used to construct a toolset confer no
authority on the caller.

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

The session is supplied with a `Toolset` at construction and retains it across
model invocations. It resolves every request against that same set; there is
no discovery during lookup that could select a different account under the
same tool name. Each request still needs a fresh authorization decision.

## Record toolset changes

Individual tools carry no version, and `ToolDefinition` owns the invariants
that make a definition valid. `ToolsetDefinition` owns the validity and
version of a collection of definitions: it enforces unique tool names and
derives its version deterministically from the complete tool definitions,
hashed in a canonical format sorted by tool name. Construction order and
composition grouping have no effect on the version. Deserialization applies
the same invariants and rejects a recorded version that disagrees with the
derived one.

Before each model invocation, the session compares the retained toolset's
version with the latest `Tools` event. On change, it appends a `Tools` event
with the `ToolsetDefinition`: the toolset version and all definitions. Omit an
initial empty declaration and record an empty one when the last tool
disappears between sessions.

Keep versions in conversation history for debugging. Model drivers omit
them from model input by default. Replay requires no discovery or execution.

## Implemented modules

Two sibling modules in the `tog` crate. This Rust sketch omits async and
ownership details.

```rust
// tog::tool — an individual tool and its portable description.
pub struct ToolName(String);

pub struct ToolDefinition { name, input_schema, output_schema, description, _meta, ... }

pub trait Tool: Send + Sync {
    fn definition(&self) -> &ToolDefinition;
    fn execute(&self, arguments: Value) -> Result<Value, OperationFailure>;
}

// tog::toolset — the contract, its concrete implementation, and the portable description.
pub trait Toolset: Send + Sync {
    fn definition(&self) -> &ToolsetDefinition;
    fn get(&self, name: &ToolName) -> Option<&dyn Tool>;
}

pub struct StaticToolset { ... }

pub struct ToolsetVersion(String);

pub struct ToolsetDefinition {
    version: ToolsetVersion,
    tools: Vec<ToolDefinition>,
}

impl ToolsetDefinition {
    pub fn try_new(tools: Vec<ToolDefinition>) -> Result<Self, InvalidToolset>;
    pub fn version(&self) -> &ToolsetVersion;
    pub fn tools(&self) -> &[ToolDefinition];
}

impl StaticToolset {
    pub fn try_new(tools: Vec<Box<dyn Tool>>) -> Result<Self, InvalidToolset>;
    pub fn try_combine(toolsets: Vec<StaticToolset>) -> Result<Self, InvalidToolset>;
}
```

`ToolDefinition` is the canonical exchange shape: its serialized JSON
intentionally conforms to the MCP `Tool` schema. `inputSchema` is required and
must describe a JSON object; `description` and `outputSchema` are optional;
optional and unknown MCP attributes survive round trips; and Tog-specific
extensions use namespaced `_meta` entries. Model drivers translate the shape
into provider-specific representations.

A caller can inspect a tool's requirements before using it.

```rust
let toolset = session_toolset(); // supplied to the session at construction
let tool = toolset.get(name).ok_or(UnknownTool)?;
surface.authorize(tool, &arguments).await?;
let result = tool.execute(arguments).await;
```

## Implementation

Implemented in one change:

1. Introduced `tog::tool` and `tog::toolset` as sibling modules within the
   `tog` crate. `tool` holds `ToolName`, the MCP-conforming `ToolDefinition`,
   the executable `Tool` trait, and the `OperationFailure` type; `toolset`
   holds the `Toolset` contract, the concrete `StaticToolset`,
   `ToolsetDefinition`, `ToolsetVersion`, construction, and composition.
   Neither module depends on conversations, model drivers, or execution
   orchestration.
2. Removed `ToolProvider` and `CompositeToolProvider`. Toolsets are constructed
   from individual tools and from other concrete toolsets; concrete
   implementations construct their own toolsets (`ShellToolset` builds the
   shell tools sharing one shell service). `ToolDefinition` owns its own
   validity, enforced at construction and deserialization, and
   `ToolsetDefinition` owns the collection's validity and version, so the
   toolset trusts its definitions.
3. The conversation records the portable `ToolsetDefinition`; the session is
   supplied with the corresponding executable `Toolset` contract object and
   retains it across model invocations. Automatic discovery before each
   invocation is removed.
4. Updated consumers directly: shell tools implement the `tool` contract,
   model drivers read the portable definition through the conversation, and
   conversation, engine, and CLI tests reflect the new modules and lifecycle.
   The engine depends on the `Toolset` contract only; the CLI, as a concrete
   construction site, depends on `StaticToolset` through `ShellToolset`.

The follow-up on version ownership is implemented: `ToolsetDefinition::try_new`
moves version derivation and duplicate-name checks from the concrete toolset,
so a caller with only the definitions can construct a valid toolset
description without executable tools or a caller-supplied version, and
`StaticToolset` delegates to that same constructor. Deserialization rejects
duplicate names and a recorded version that disagrees with the definitions. A
version supplied to a `ToolsetDefinition` by a caller is not possible: no such
constructor exists.

The `Toolset` trait is implemented by `StaticToolset` and by the shell
toolset. The shell toolset and composition tests exercise the contract. No MCP
server and no new policy engine were required.

## Verification

- Construct toolset definitions from portable definitions alone (including
  empty ones) and toolsets from individual tools and from other toolsets:
  empty construction, duplicate name rejection (construction and
  deserialization), rejection of a serialized version that disagrees with the
  definitions, and missing names are covered in `toolset` and engine tests.
- Change the definitions: each change produces one new `Tools` event;
  regrouping the same tools and grouping them differently across composition
  produce none.
- A session retains its supplied toolset across invocations; reopening a
  conversation with the same toolset records no redundant definition, and
  reopening with a different toolset (including an empty one) records the
  change.
- Start a shell process and follow its output across invocations: the
  conversation records the correlated responses.
- Tool definitions serialize to MCP `Tool` JSON and independently authored MCP
  fixtures round trip: minimal and complete definitions, optional and unknown
  attributes, namespaced `_meta`, rejected non-object input schema roots, and
  any output schema root are covered by contract tests.
- The `Toolset` contract is exercised independently of its implementation: a
  contract test resolves and describes tools through `Box<dyn Toolset>`, and
  the engine's session depends on the contract while the CLI constructs a
  concrete `StaticToolset` via `ShellToolset`.
- Authorization and MCP remain design constraints preserved by the contract;
  this change does not implement either, and discovery tools that operate on
  toolsets are not implemented.

## Future direction

### Alternative toolset implementations

`Toolset` is a contract, so composite, filtered, indexed, or lazily resolved
toolsets are possible implementations with different storage, composition,
and resolution decisions. The current borrowed lookup — `get(&self) ->
Option<&dyn Tool>` — may need revisiting if lazy or remote resolution becomes
a concrete requirement, for example returning a future or an owned handle.
None of these alternatives are implemented; no `ToolProvider` abstraction is
introduced.

### Should Tog map tool definitions at the MCP boundary?

Today Tog serializes `ToolDefinition` directly as an MCP `Tool`. This keeps
one representation, but the core type also carries MCP metadata and unknown
fields so they survive a round trip.

When implementing an MCP integration, compare that approach with an explicit
mapping between Tog's definition and an MCP descriptor. Check whether the
mapping simplifies native tools and model drivers enough to justify a second
representation. Decide where to retain MCP-only fields and whether a change
to those fields should change the toolset version recorded in a conversation.

Keep the existing MCP compatibility tests as acceptance criteria for either
approach. Leave the mapping decision open until we have a concrete integration.

### Discovery and refresh

Toolset discovery and refresh may become explicit operations. External sources
such as MCP servers and GitHub configurations can change independently of a
conversation. We want to control when those changes become visible to the
conversation and record resulting toolset changes.

Refresh should be an explicit, observable operation that can be initiated by a
human, agent, or automation. It is not implemented in this change; no refresh,
refresh policies, or additional abstractions to support refresh are introduced.

### Implementation versioning

Implementation versioning may also be reflected in the toolset version. An
implementation can change without its tool definitions changing — for example,
a new executable build or a GitHub configuration revision. We may eventually
want such changes to produce a new toolset version, so the conversation
records them. This is deferred until a concrete requirement informs the
design; provenance and implementation versions are not part of the current
`Toolset`.