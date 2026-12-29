# Conversation and model-driver boundary

The conversation records meaning shared by the application and model providers.
A driver consumes a fixed view of that history and returns a restricted set of
outputs. Execution owns the work around that invocation. This keeps provider
translation separate from decisions about when work runs and when it is complete.

## Ownership

The current vocabulary includes user content, turn boundaries, model requests
and responses, assistant responses, tool requests and responses, provider-specific
events, context, instructions, observations, tool declarations, and automation.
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
`ConversationView` is the standard interpretation of that history, and it
distinguishes three representations:

- **Recorded history** (`events`) is the immutable sequence of conversation
  events.
- **Effective state** (`instructions`, `observations`, `tools`) is the state
  applicable at this point in history.
- **Interpreted history** (`history`) is the chronological representation of the
  conversation suitable for consumption by model drivers.

The conversation domain owns how history is read and interpreted; the model
driver consumes the result rather than re-deriving it. `TurnInput` wraps a view
already bounded to the request's `input_through` and delegates to it.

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

`Instructions` record durable model-visible guidance. An `Instruction` carries a
mandatory non-empty `source` recording where it came from, and `content`. The
source is the instruction's only identity. `InstructionSet` owns the ordered
collection and requires unique sources. An `Instructions(InstructionSet)` event
supplies the complete immutable set: a later event replaces the entire effective
set, and an empty set clears previously recorded instructions. Every event
remains in history. `ConversationView::instructions()` exposes the most recent
set within the view's boundary, mirroring `tools()`. Model drivers translate it,
bounded by the invocation's `input_through` event, into each provider's native
system-instruction mechanism, preserving order and source. Discovery and loading
are not part of this boundary. Local configuration resolves and loads instruction
files. The CLI selects the resulting set for an invocation. The engine reconciles
a supplied set with the effective conversation view when it submits a user
request. It records a changed set and the user event in one ordered append.
Omitting a set leaves effective instructions unchanged. An explicit empty set
clears them.

`Observations` record descriptive facts about the circumstances in which the
agent operates. An `Observation` carries a mandatory non-empty `source` that is
its identity, and `content`. An `Observation` event establishes an observation;
an `ObservationRemoved` event carries the source and removes the observation.
`ConversationView::observations()` exposes the effective observation set,
bounded at the last `TurnStart`: observation changes recorded during an active
turn become effective at the following turn, so multiple model invocations
within a turn operate under a consistent environment.

For model input, `ConversationView::history()` interprets the recorded events
chronologically and uses `TurnStart` as the boundary that establishes the
effective environment for a turn. The interpretation consolidates observation
changes between successive turn boundaries, appending newly established and
changed observations and removals for previously visible observations no longer
present, and omitting unchanged observations. It is built by appending only;
observations may follow the triggering user in the interpreted history. Model
drivers translate this interpreted sequence into provider input, rendering
observations as labeled descriptive content distinct from the instruction
channel and from user-authored messages; observations never acquire
instructional authority. How observations are produced is not part of this
boundary.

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
