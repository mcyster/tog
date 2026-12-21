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
| Conversation | Immutable, ordered events and their meaning; shared references, context, and tool definitions |
| Session | Identifies one source of interaction and carries that terminal's current conversation selection across invocations |
| Model driver | Translate bounded conversation input and provider output; preserve portable meaning alongside provider-specific state |
| Execution | Commit requests, invoke models, execute tools, and record call and turn outcomes |
| Storage | Persist events, sessions, and immutable assets behind contracts; keep filesystem mechanics outside event meaning |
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

## Where the implementation stands

Tog is a Cargo workspace of focused crates under `crates/`. The `tog` crate holds
the portable conversation and event model, the model-driver interface, asset
definitions, and the storage contracts. `tog-context` supplies the environment and
toolset; `tog-engine` executes conversations; `tog-tools` and `tog-store-local`
hold concrete tool and filesystem-store implementations; and `tog-cli` composes
the `tog` executable. Each model-driver provider lives in its own crate: 
`tog-driver-openai` for the OpenAI Responses API,
`tog-driver-openrouter-completions` for OpenRouter's OpenAI-compatible chat
completions API, `tog-driver-openrouter-responses` for OpenRouter's Responses
API, and `tog-driver-gemini-interactions` for Google's Gemini Interactions API.

Within the workspace, `Conversation` defines the event model, `ModelDriver` its
provider boundary, and each driver crate its concrete integration.
`ConversationSession` coordinates a bounded loop with sequential tool execution.
The CLI selects a driver, local storage, and concrete tools. Assets are immutable
files managed through `AssetStore`.

The context/session model must not be inferred from the existing
`ConversationSession` name. `Session` describes continuity across interactions:
each CLI invocation resolves its Unix session key, maps the key to a `Session`
under the data directory, and follows that session's `current_conversation`
selection. A recycled Unix session ID starts a fresh session; `tog :session
adopt` reattaches a terminal to an earlier session, and `tog :conversation use`
changes only the selected conversation. The existing engine type keeps its
coordinating role; reconciling its name is separate work.

The session store exposes primitive operations and composes convenience
operations from them. `get`, `find`, `adopt`, `create`, and `edit` are the
primitives: `find` and `get` have no side effects, `adopt` binds a key to an
existing session, and `create` and `edit` return a `SessionBuilder` describing
intended changes that are applied at `save`. `get_or_create` composes
`find`, `create`, and `adopt`, and is the single place that owns the
resolve-or-create lifecycle, including protection against Unix session ID
reuse. This keeps lifecycle policy out of the CLI and out of individual
storage implementations, and it lets a future storage implementation apply a
single attribute change without rewriting unrelated state.

Daemon scheduling, automatic recovery and retries,
and concurrent tool dispatch remain planned work.

## Read further when the work needs it

- For event ownership, model input, and completion rules, read the
  [conversation boundary](architecture/conversation.md).
- For asset identity and persistence, read [assets](assets.md).
- For executable tools and shell behavior, read [tools](tools.md).
- For the crate responsibilities and dependency rules, read the
  [crate-boundary design](designs/organize-crate-boundaries.md).
- For future scheduling, recovery, and side-effect constraints, read the
  [durable-execution plan](plans/execute-commands-durably.md).

Plans describe intended changes. Their presence does not make a proposed API or
capability part of the current architecture.