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

## Where the implementation stands

Tog is a Cargo workspace of focused crates under `crates/`. The `tog` crate holds
the portable conversation and event model, the model-driver interface, asset
definitions, the storage contracts, and the `tool` and `toolset` modules: an
individual tool with its MCP-conforming definition, and the immutable versioned
toolset. `tog-context` supplies the environment; `tog-engine` executes
conversations; `tog-tool-shell` and `tog-store-local` hold concrete tool and
filesystem-store implementations; and `tog-cli` composes the `tog` executable.
Each model-driver provider lives in its own crate: `tog-driver-openai` for the
OpenAI Responses API, `tog-driver-openrouter-completions` for OpenRouter's
OpenAI-compatible chat completions API, `tog-driver-openrouter-responses` for
OpenRouter's Responses API, and `tog-driver-gemini-interactions` for Google's
Gemini Interactions API.

Within the workspace, `Conversation` defines the event model, `ConversationStore`
its retrieval-and-append contract, `ModelDriver` the provider boundary, and each
driver crate its concrete integration. Concrete tools implement the `Tool`
trait and toolsets are constructed by implementations such as `ShellToolset`.
`ConversationSession` coordinates a bounded loop with sequential tool execution
against the `Toolset` it is supplied with and retains. The CLI selects a driver,
local storage, and constructs the shell toolset for the session. Assets are
immutable files managed through `AssetStore`.

The context/session model must not be inferred from the existing
`ConversationSession` name. Daemon scheduling, automatic recovery and retries,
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