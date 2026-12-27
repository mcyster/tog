# Architecture

Tog builds agentic work around a durable conversation. The conversation preserves
what was requested and what happened; model drivers interpret it for providers,
and execution coordinates the work. Keeping these responsibilities separate lets
the same conversation outlive a particular model, interface, or process.

The [project principles](principles.md) explain the priorities guiding these
boundaries and future changes.

## The important boundaries

| Concept | Responsibility |
| --- | --- |
| Conversation | Immutable, ordered events and their meaning; shared references, context, and recorded toolset definitions |
| Tools | A tool describes and executes one capability. A `Toolset` is the contract for a collection of available capabilities; `ToolsetDefinition` owns the collection's validity and version, derived from the tool definitions. |
| Model driver | Translate bounded conversation input and provider output; preserve portable meaning alongside provider-specific state |
| Execution | Commit requests, invoke models, execute tools, and record call and turn outcomes |
| Storage | Persist events and immutable assets behind contracts; keep filesystem mechanics outside event meaning |
| Application | Choose implementations and provide the command-line or other user interface |

A model driver requests tool work through events. It does not execute tools.
It does not own the turn.

Assistant text is content. It is not a completion signal. Every terminal model
response records whether the turn should end or the model needs another
invocation. A model attempt and the turn have separate outcomes.

Recorded history is the source for reconstruction. Replaying it must not execute
external work. Model-visible semantic state belongs in events or immutable
references; credentials and execution machinery remain outside that history.
Portable conversation meaning must not depend on another provider's protocol.

## Workspace organization

Start with the contract in [`tog`](../crates/tog/src/lib.rs) to understand
what an implementation must provide. Start with the application to see which
implementations run together.

| Role | Crate | Responsibility |
| --- | --- | --- |
| Foundation | `tog` | Defines conversations, events, assets, tools and toolsets. Owns the model driver and storage contracts. |
| Runtime | `tog-context` | Resolves the environment available to the application. |
| Runtime | `tog-engine` | Runs conversations, invokes models, dispatches tool calls and records outcomes. |
| Application | `tog-cli` | Handles command-line interaction and selects the driver, stores and tools. |

### Implementation crates

Each integration keeps its dependencies and implementation details in its own
crate. A tool family can share services and state within that crate.

| Crate family | Contract in `tog` | Example |
| --- | --- | --- |
| `tog-driver-*` | `model_driver::ModelDriver` | `tog-driver-openai` |
| `tog-tool-*` | `tool::Tool` | `tog-tool-shell` |
| `tog-store-*` | `conversation_store::ConversationStore` and `asset_store::AssetStore` | `tog-store-local` |

### How the CLI runs a conversation

The CLI selects a driver and local storage. It builds a shell toolset and
passes it to the engine through the `Toolset` contract. `ConversationSession`
retains the executable toolset across model invocations. The conversation
records its portable `ToolsetDefinition` so the driver can present the tools
to the model. The engine executes requested tools sequentially against the
retained toolset and depends only on the contract, never on a concrete
toolset implementation.

The context/session model must not be inferred from the existing
`ConversationSession` name. Daemon scheduling, automatic recovery and retries,
and concurrent tool dispatch remain planned work.

## Read further when the work needs it

- For event ownership, model input, and completion rules, read the
  [conversation boundary](architecture/conversation.md).
- For asset identity and persistence, read [assets](assets.md).
- For executable tools and shell behavior, read [tools](tools.md).
- For crate dependency rules, read the
  [crate-boundary design](designs/organize-crate-boundaries.md).
- For future scheduling, recovery, and side-effect constraints, read the
  [durable-execution plan](plans/execute-commands-durably.md).

Plans describe intended changes. Their presence does not make a proposed API or
capability part of the current architecture.