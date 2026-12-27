# Conversation and model-driver boundary

The conversation records meaning shared by the application and model providers.
A driver consumes a fixed view of that history and returns a restricted set of
outputs. Execution owns the work around that invocation. This keeps provider
translation separate from decisions about when work runs and when it is complete.

## Ownership

The current vocabulary includes user content, turn boundaries, model requests
and responses, assistant responses, tool requests and responses, provider-specific
events, context, instructions, tool declarations, and automation.
`ConversationEvent` owns its identity, conversation identity, timestamp, and
payload. Event meaning does not depend on the store's ordering or transaction
framing: position and schema version are private storage concerns inside the store.

The store validates what it appends. An event belongs to the conversation it is
appended to, and event IDs are unique within the conversation. These checks keep
a successful append readable and keep event IDs unambiguous for concurrency and
replay.

`ModelDriver` returns only assistant responses, tool requests, model responses,
and model-specific events. The session commits the model request first and gives
the driver an immutable input view bounded by the recorded `input_through` event.
The driver cannot create the authoritative request, accept user input, or close
the turn.

`ConversationView` represents a conversation at one point in its history. It
owns a bounded event history: the whole conversation (`latest`) or the events
through an inclusive boundary event (`through`, validated at construction).
Every view method (`events`, `tools`, `instructions`) interprets that same
bounded history, so the conversation domain owns how history is read and the
model driver consumes the result rather than re-deriving it. `TurnInput` wraps a
view already bounded to the request's `input_through` and delegates to it.

`ModelSpecificEvent` declares whether it is durable or unpersisted; durable is
the default, and every other payload is durable. `ConversationEvent::persistence()`
exposes the policy. The session gives both kinds an identity and timestamp and
delivers them to live subscribers; only durable events are appended to the store.
Unpersisted events never enter reconstructed conversation state or provider
input, and they do not trigger tool execution or change control flow. Intermediate
provider progress stays live while completed assistant outputs, tool requests,
outcomes, usage, and failures remain durable.

`Tools` records the `ToolsetDefinition` the caller offers: the toolset
version and the complete set of definitions. Executable implementations live
outside the conversation; the session is supplied with the corresponding
`Toolset` and retains it across model invocations. `Context` supplies named,
typed values that consumers interpret when applicable. Neither a context value
nor provider-specific display text automatically becomes model input.

`Instructions` record durable model-visible guidance. An `Instruction` carries
an identity, a mandatory non-empty source recording where it came from, and
content. Setting an
instruction appends an `InstructionSet` event; unsetting it appends an
`InstructionUnset` event carrying the identity. The effective set is derived by
replaying events in order: an `InstructionSet` for a new identity appends an
instruction, for an existing identity replaces its value in place (preserving
position), and an `InstructionUnset` removes the identity. All set and unset
events remain in history. `ConversationView::instructions()` exposes the
ordered effective set. Model drivers translate it, bounded by the invocation's
`input_through` event, into each provider's native system-instruction mechanism,
preserving order and source. How instructions are discovered or loaded is not
part of this boundary.

`ToolDefinition` is the canonical exchange shape for a tool: its serialized
JSON intentionally conforms to the MCP `Tool` schema (MCP specification
2026-07-28, schema, `Tool`
[modelcontextprotocol.io/specification/2026-07-28/schema#tool](https://modelcontextprotocol.io/specification/2026-07-28/schema#tool)),
so a native Tog tool and an MCP tool represent each other without loss. Field
names match MCP (`inputSchema`, `outputSchema`, `_meta`), optional and unknown
attributes survive round trips, and Tog-specific extensions use namespaced
`_meta` entries. Contract tests guard this compatibility with independently
authored MCP JSON fixtures. Model drivers
translate this shape into provider-specific representations. Toolset
identity, toolset versions, executable implementations, and runtime
authorization stay outside `ToolDefinition`.

## Calls and turns

A model response closes one attempt. The session records its ordered output
references, its observed outcome, and the driver's continuation decision.

Every terminal response records a continuation:

- `complete`: the turn should end.
- `continue`: execute the requested tools, then invoke the model again.

The driver derives the decision from provider semantics. A failed attempt may
also request continuation. Assistant text can accompany tool requests. It can
also be absent from a successful call. Neither text nor the absence of tool
requests decides completion.

The session follows the recorded continuation:

- `continue`: the session executes the requested tools sequentially. It records
  their results. It invokes the model again. It bounds continuation rounds.
- `complete`: the session ends the turn. A successful response ends it as
  `succeeded`. A failed response ends it as `failed`. Assistant text is not
  required.

A `complete` response can leave requested tools unexecuted. The session
preserves the response. It answers each unexecuted tool request with a durable
failure. Then it ends the turn.

The session records normal stream exhaustion without a terminal response as
failure.

This does not promise complete recovery from every interruption. Invocation or
stream errors can escape before a terminal event is written. Automatic retries,
recovery, and tools running while model output is still arriving belong to the
[durable-execution plan](../plans/execute-commands-durably.md).

## Follow the boundary into detail

For the exact declarations and permitted output variants, start with
[`conversation/events.rs`](../../crates/tog-conversation/src/conversation/events.rs)
and
[`model_driver.rs`](../../crates/tog-model-driver/src/model_driver.rs). For the
store contract that retrieves conversations and atomically appends events, read
[`conversation_store.rs`](../../crates/tog-conversation/src/conversation_store.rs).
For orchestration behavior, read
[`conversation_session.rs`](../../crates/tog-engine/src/conversation_session.rs).

For the broader semantic intent, provider replay, and event relationships, read
[the conversation model](../conversation.md). It includes intended guarantees
beyond the current executor. For the earlier alternatives and their disposition,
read the [conversation plan](../plans/conversation-design.md).
