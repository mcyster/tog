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
| Conversation | Immutable, ordered events and their meaning; shared references, context, instructions, and recorded toolset definitions |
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

Start with the four foundation crates to understand what an implementation
must provide. Start with the application to see which implementations run
together.

| Role | Crate | Responsibility | Depends on |
| --- | --- | --- | --- |
| Foundation | `tog-tool` | Defines a tool and its portable description, and a toolset as a versioned collection of tools. | — |
| Foundation | `tog-conversation` | Defines the conversation, its events, and the storage contracts that preserve it: conversations, stores, and assets. | `tog-tool` |
| Foundation | `tog-model-driver` | Defines the contract through which a model participates in a conversation, with its input, output, and error types. | `tog-conversation`, `tog-tool` |
| Foundation | `tog-session` | Remembers the participant's current conversation selection, defines the session persistence contract, and the `SessionKey` identity contract a surface uses to name a session. It hosts no concrete session key. | `tog-conversation` |
| Runtime | `tog-context` | Resolves the environment available to the application. | — |
| Runtime | `tog-engine` | Runs conversations, samples and reconciles observation proposals, invokes models, dispatches tool calls and records outcomes. | `tog-conversation`, `tog-model-driver`, `tog-tool` |
| Application | `tog-cli` | Handles command-line interaction, resolves the participant's session with `UnixSessionKey`, and selects the driver, stores, observation providers and tools. | runtime and foundation crates |

The boundaries exist so each concept stays independent of the others' machines:

- A tool needs no conversation, model driver, or execution environment. A
  developer implements a tool against `tog-tool` alone.
- A conversation records meaning, including tool definitions, without
  executing tools or invoking models. Conversation events can reference tool
  definitions, so `tog-conversation` depends on `tog-tool` and nothing else in
  this workspace. Assets can exist independently of conversations, but a
  conversation that references an asset cannot be reconstructed without it;
  asset identity and persistence are therefore part of the conversation
  architecture.
- A model driver translates bounded conversation input into provider output.
  It depends on the conversation it reads and the tool definitions it
  presents, never on an execution engine.

Cargo enforces these dependencies. Dependencies point toward contracts:
integrations depend on the foundation crates, never the reverse.

### Implementation crates

Each integration keeps its dependencies and implementation details in its own
crate. A tool family can share services and state within that crate.

| Crate family | Contract | Example |
| --- | --- | --- |
| `tog-driver-*` | `tog_model_driver::ModelDriver` | `tog-driver-openai` |
| `tog-tool-*` | `tog_tool::Tool` | `tog-tool-shell` |
| `tog-store-*` | `tog_conversation::ConversationStore`, `tog_conversation::AssetStore`, and `tog_session::SessionStore` | `tog-store-local` |

### How the CLI runs a conversation

A session key identifies the participant's session within the namespace of one
surface. The `tog_session::SessionKey` contract exposes only a namespace and a
value, so the session domain and its stores never enumerate or depend on the
surfaces that use them. `tog-session` defines the contract but hosts no concrete
key. Each surface provides its own implementation; the CLI provides
`UnixSessionKey`, which identifies a Unix session by its session identifier,
boot identifier, and session leader's start time so recycled identifiers are
treated as new sessions. Introducing another surface requires implementing
`SessionKey` in that surface without changing `tog-session` or any store.

Local configuration owns filesystem discovery and loading for instruction files.
The CLI selects the complete ordered `InstructionSet` applicable to each
invocation. The engine reconciles a supplied set with the conversation and
atomically records any required `Instructions` event before the `User` event.
The conversation alone defines replacement and historical interpretation. The
engine has no filesystem or discovery-policy dependency.

The CLI selects the observation providers it registers on every user request.
The working directory provider proposes the directory the user invoked tog from
(the `cli.cwd` source), shared with instruction discovery, while the shell tool
changes its own directory independently. The engine samples the registered
providers once at submission, compares each proposal with
`ConversationView::observation(source)`, and atomically records changed
observations with any changed instructions and the user message before the
`User` event. The engine knows the `ObservationProvider` contract but no
concrete provider, so another surface can register its own sources.

The CLI selects a driver and local storage. It derives a `UnixSessionKey` from
the current process, reads that session's current conversation selection, and
asks the engine to open the selected conversation or create a new one. Once a
new conversation is created, the CLI persists the selection so later
invocations continue it. It builds a shell toolset and passes it to the engine
through the `tog_tool::Toolset` contract. `ConversationSession` retains the
executable toolset across model invocations. The conversation records its
portable `ToolsetDefinition` so the driver can present the tools to the model.
The engine executes requested tools sequentially against the retained toolset
and depends only on the contract, never on a concrete toolset implementation.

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