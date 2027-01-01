# Conversation and model-driver boundary

The conversation vocabulary is intentionally part of the model driver API.
Drivers translate between conversation semantics and provider protocols.
The engine owns persistence and execution.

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
`ConversationView` distinguishes recorded history (`events`) from effective
state (`instructions`, `observation(source)`, `tools`). The conversation domain
owns how history is read; the model driver consumes the result rather than
re-deriving it.

`ModelRequestInput` gives a model driver the bounded input for one model
request. A turn is a unit of work that can involve multiple model requests, each
an individual invocation with its own identity and fixed input boundary.
`ModelRequestInput::new(conversation, model_request_id)` locates the recorded
`ModelRequest` event, derives the `input_through` boundary from it (the recorded
request is authoritative), and constructs a `ConversationView` bounded to that
boundary. It returns a typed error if the request ID is missing or does not name
a `ModelRequest`. `ModelRequestInput::events()` yields `ModelInputEvent` values
in received order, and `instructions()`, `tools()`, and `model_request_id()`
remain available separately. The driver receives the bounded input for its
particular invocation, independent of subsequent conversation events. Model
drivers determine how to consume those events and translate them into
provider-specific requests, including deciding whether a `ModelSpecificEvent`
is compatible with the current model and provider; they do not access raw
conversation events.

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
`ConversationView::observation(source)` returns the latest effective observation
for a source, or `None` if it was removed or never recorded, supporting
observation reconciliation without constructing the complete effective set.

Surfaces select the observation providers for a request. Each provider proposes
one observation for its source, or proposes nothing to leave an earlier
observation alone. The engine samples the registered providers once at
submission, compares each proposal with `ConversationView::observation(source)`,
and atomically records changed observations with any changed instructions and
the user message before `TurnStart`. A proposal whose source repeats within the
request is rejected before anything is appended. The engine knows the
`ObservationProvider` contract but no concrete provider, so other surfaces can
choose their own sources.

For model input, `ModelRequestInput::events()` exposes the conversation events
available to a model driver as `ModelInputEvent` values, preserving the received
order of the recorded events: a non-reorganizing translation that keeps provider
caching stable. Model drivers translate these events into provider input, rendering
observations as labeled descriptive content distinct from the instruction
channel and from user-authored messages; observations never acquire
instructional authority. How a provider produces an observation is not part of
this boundary.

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
