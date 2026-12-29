# Conversation Model

The Conversation Log is `tog`'s ordered append-only record stream. It records requested work and semantic facts without exposing provider transport protocol.

This document describes semantic intent, including guarantees beyond the current
executor. For implemented event ownership and execution behavior, start with the
[conversation boundary](architecture/conversation.md). The
[durable-execution plan](plans/execute-commands-durably.md) covers future recovery,
retry, and scheduling behavior. The [earlier Phase 1 design](conversation-design.md)
is historical and must not be used as the current API.

The flat event vocabulary and common model-call lifecycle are implemented.
Automatic recovery, retries, and concurrent dispatch are not implied by their
presence in this model.

## Conversation

A conversation begins with its first accepted semantic event. `Conversation` is an immutable projection reconstructed from ordered events carrying one `ConversationId`:

```text
Conversation
    id
    events

Conversation History
    ConversationEvent 0
    ConversationEvent 1
    ...
```

There is no independently persisted conversation record and no empty persisted conversation. Construction rejects an empty event sequence and mixed conversation IDs. The store guarantees commit order; provider input projections may omit events while preserving that order.

The semantic Conversation projection answers:

> What happened in the conversation?

It is the stable source for semantic replay and consumers such as the CLI, automation, search, and future user interfaces.

## Completeness

The Conversation Log must be self-contained with respect to model-visible semantic state. Everything visible to a model, including content, instructions, context, model-visible tool descriptions and schemas, tool requests and responses, and referenced files or images, must be present in the log or immutably referenced by it.

Executable tool implementations, provider credentials, transport configuration, retry policy, and orchestration remain external. Their model-visible descriptions and schemas do not: those must be recorded or immutably referenced so a compatible `ModelDriver` can construct its request from the conversation alone.

## Event-Sourced State

The Conversation Log event-sources requested work, semantic conversation state, and turn lifecycle. Its records preserve command intent and durable facts. The current conversation view is derived by replaying semantic records and resolving immutable content references; it must not depend on a separately mutable representation.

New semantic state is introduced by appending events, never by modifying earlier events. Derived projections, indexes, summaries, and provider requests may be rebuilt from the log and its immutable references.

This does not mean that all of `tog` is part of the model-visible conversation. Provider transport events, raw streaming deltas, credentials, diagnostics, and execution mechanics remain outside the semantic projection. Commands are retained in the ordered log because requested work is durable system input.

## The Event Vocabulary

`ConversationEvent` is a flat vocabulary. There is no separate `Command` or
`Fact` division, no `Message` wrapper, and no `Lifecycle` branch: a request can
be a fact to one consumer and a command to another, and the concrete contract of
each event describes who acts on it. The serialized `type` discriminator is a
storage concern, not a second domain hierarchy.

```text
User
TurnStart
TurnEnd
AssistantResponse
ToolRequest
ToolResponse
ModelRequest
ModelResponse
ModelSpecificEvent
Automation
Context
Instructions
Observation
ObservationRemoved
Tools
```

`User` is the durable record of submitted input: it is both the request to
process and the accepted content. `TurnStart` records actual start and references
the `User` that prompted it; it never substitutes for queued intent. `TurnEnd`
records the terminal turn outcome. `ModelRequest` records one driver/model
attempt (its turn, source, bounded `input_through` event, dependencies, and retry
relationship) and is committed by the engine before the driver runs. The engine
records the terminal `ModelResponse` it receives and completes its
`output_event_ids` from the outputs committed during that call.

The vocabulary should grow only when a repeated semantic or lifecycle need justifies another event type.

## Model Calls And Turns

A model call is one attempt within a turn. The engine selects a committed input
boundary and its history from one snapshot, then commits a `ModelRequest`
containing the model selection, input boundary, and turn association before
invoking the driver. If the request cannot be committed, the driver must not run.
Recording intent after starting an HTTP request leaves a crash window in which
external work has no durable record.

The driver receives that request and immutable input. It translates provider
input and output; it does not create the authoritative attempt identity or accept
pending user requests on the engine's behalf. Provider request IDs remain
optional metadata.

The engine commits output associated with the request and one terminal
`ModelResponse`. The response records the observed outcome, ordered output
references, and known usage with its completeness. The driver supplies provider
observations; the engine also records failures it observes outside the driver,
such as a timeout. Stream exhaustion without a terminal response is not success,
even if assistant text was already committed.

An assistant message is content. It is not turn completion. It may precede
tool requests or accompany them. A successful call may have no assistant
message.

Every terminal `ModelResponse` records a continuation:

- `complete`: the model is done.
- `continue`: the model needs another invocation.

The driver derives the decision from provider semantics. A failed attempt may
also request continuation. The engine follows the recorded continuation. The
engine bounds continuation rounds.

A turn succeeds when its terminal response is `complete` and `succeeded`.
A turn fails when its terminal response is `complete` and `failed`.
The engine records the decision as `TurnEnd`. A final assistant message is not
required. Closing a call that requested tools does not close its turn.
A failed call may be retried within a turn that ultimately succeeds.

## Layered Semantic Representation

Portable meaning and provider replay state serve different purposes. This
separation is part of tog's original intent: changing drivers should preserve
meaningful conversation history without requiring another provider's protocol.

Driver-specific data enriches portable semantics; it must not replace them. The portable representation must contain enough information for another compatible driver to continue meaningfully, and semantically important structured concepts remain structured. For example, a tool request retains its portable tool name, arguments, and request reference even if it also contains a provider-specific call identifier.

| Representation | Purpose |
| --- | --- |
| Portable content | User input, assistant content, structured tool requests and results understood by compatible drivers |
| Provider replay state | Opaque, versioned data a compatible driver can use to preserve native continuation |
| Execution records | Requests, outcomes, dependencies, and lifecycle used by the engine; not prompt text by default |

A `ModelRequest` owns the model source and configuration for the attempt it
records. Provider-specific model data that is not part of the portable contract
travels in `ModelSpecificEvent` values or as the opaque attachment on a tool
request. Raw provider transport events do not become semantic conversation
events merely because they are provider-specific.

Preserve provider state through serialization and reconstruction even when its
driver is unavailable. Reading the log does not require interpreting that state.
Using it for native replay does: a driver must recognize its format and version.
A reasoning summary is portable communication, not a substitute for opaque
reasoning state, and opaque state must never be converted into prompt text.

Portable continuation may omit optional enrichment. If the requested native
continuation requires state the selected driver cannot interpret, report that
limitation explicitly; do not silently claim equivalent replay. Preserving data
alone does not implement replay, and replay does not promise identical model
responses. Raw transport deltas remain outside the durable semantic vocabulary.

The engine determines the input boundary and eligible history. The driver
converts that history to provider input and interprets supported replay state.
Decorators are an implementation style for this separation, not a requirement
of the conversation model.

## Event Meanings

### User

`User` records user-provided input. One event may contain multiple content parts, such as text with an image or file.

Large or binary content belongs in a content store and is referenced by a strongly typed durable ID. Conversation events should not embed large payloads directly.

### Turns

`TurnStart` records that a turn began. It references the `User` event that
prompted it, when one did. It records the input boundary event selected at
start. `TurnEnd` records the terminal outcome of the turn: `succeeded`, or
`failed` with the portable failure details.

Assistant output is content. It is not turn completion. The continuation of the
terminal model response decides whether the turn finishes. The attempt outcome
decides whether that finish succeeded.

### AssistantResponse

`AssistantResponse` records the model's actual response to the conversation. It
references its model request, participates in portable continuation, and is the
content consumers render as the answer.

### ModelRequest, ModelResponse, And ModelSpecificEvent

`ModelRequest` records one attempt: its turn, the model source, the fixed
`input_through` event that bounds the conversation used to construct input,
and any `depends_on` tool requests it waits for. Retried attempts reference
their predecessor through `retry_of`; retry scheduling is runtime policy, not a
requirement of this slice.

`ModelResponse` is the terminal response to one model request. It references the
request. It lists the ordered durable output ids it produced. It carries:

- the attempt outcome: `succeeded`, or `failed` with portable failure details
- the continuation: `complete`, or `continue`
- known usage

The continuation is separate from the outcome:

- `complete`: the turn should end.
- `continue`: the engine executes the requested tools. Then it invokes the
  model again.

`continue` permits reasoning-only work. It also permits provider-side tool work
without a final answer. A failed attempt may request continuation. This is a
bounded escape hatch. The engine decides the turn from the attempt outcome only
when the response records `complete`.

A `complete` response can leave requested tools unexecuted. The engine keeps
the response. It records a failed `ToolResponse` for each unexecuted request.
Then it ends the turn.

Only one terminal response exists per model request. A stream that ends without
a terminal response is closed by the engine as a failed `ModelResponse`. It is
never treated as success.

`ModelSpecificEvent` carries model-request reference, provider event type,
payload version, provider-specific payload, and an optional human-readable
message. The message is for display only; its presence does not make the event
assistant content or provider input. Compatible drivers interpret their payloads
for native replay; other drivers ignore them.

Operation failures reuse one portable shape: a `category`, a message, retry
guidance, and known-versus-uncertain execution outcome. Failure belongs to the
operation that failed:

| Operation | Durable outcome |
| --- | --- |
| Tool execution | The correlated `ToolResponse`, including failure details |
| Model attempt | Its `ModelResponse`, including failure details |
| Turn | `TurnEnd` with the engine's terminal outcome |

Tool failure belongs to the `ToolResponse`, model-attempt failure to the
`ModelResponse`, and turn failure to the `TurnEnd`. A tool failure can be input
to a subsequent model call, and a failed model attempt can be retried. Storage
failures are never relabeled as provider failures.

`ModelDriverError` is not durable conversation state. It carries detailed Rust
control-flow information from invocation setup or stream consumption. Provider
failure is recorded as a failed `ModelResponse` on the driver stream or by the
engine on timeout or stream end. The engine must record an appropriate call
outcome when such a failure escapes, if storage remains available. Committed
partial output remains in history. Raw provider bodies, credentials, stack
traces, and sensitive request data are not copied into durable events.

For example, several provider events may project to one response:

```text
text.delta "Hel"
text.delta "lo"
output.done
    -> AssistantResponse(model_request_id=..., content="Hello")
```

### Context

`Context` records named, typed conversation-associated values, such as
instructions, working directory, selected files, project, or permissions.
Each context carries a resolved type identifier, a name (defaulting to the
resolved type), and a JSON value; consumers that understand a type interpret and
validate its payload. The latest context event under a name replaces the
effective value for that name regardless of its previous type; earlier events
remain unchanged. Context is distinct from user input, is not automatically sent
to the model, and is not passed to every tool.

A workspace can be recorded as `Context(name: "workspace", type:
"tog.workspace", value: ...)`; workspace shape and its session relationship are
separate work. If workspace and toolset change as one logical operation, their
events are appended atomically.

### Instructions

`Instruction` records durable, model-visible guidance. It carries a mandatory
non-empty `source` recording where the guidance came from, and `content`. The
source is the instruction's only identity.

`InstructionSet` owns an ordered collection of instructions and requires unique
sources. An `Instructions(InstructionSet)` event supplies the complete immutable
set. A later event replaces the entire effective set, and an empty set clears
previously recorded instructions. Every event remains in history.
`ConversationView::instructions()` exposes the most recent set within the view's
boundary. Model drivers translate that set, bounded by an invocation's
`input_through` event, into each provider's native system-instruction mechanism,
preserving order and source. Local configuration discovers and loads instruction
files without depending on conversation semantics. The CLI converts the complete
ordered collection to an `InstructionSet`. When the CLI submits a user request,
the engine compares that set with the effective conversation view and records a
replacement only when needed. It atomically places any replacement before the
user event. A loading failure records neither a partial replacement nor the user
request.

### Observations

`Observation` records a descriptive fact about the circumstances in which the
agent operates. It carries a mandatory non-empty `source` that is its identity,
and `content`. An `Observation` event establishes an observation; an
`ObservationRemoved` event carries the source and removes the observation.

Observations are descriptive, not prescriptive. For model input,
`ConversationView::history()` interprets the recorded events chronologically and
uses `TurnStart` as the boundary that establishes the effective environment for
a turn. Observation changes are consolidated between successive turn boundaries:
changes recorded during an active turn become effective at the following
`TurnStart`, so multiple model invocations within a turn operate under a
consistent environment. The interpretation appends newly established and
changed observations and removals for previously visible observations no longer
present, and omits unchanged observations. It may present an observation after
the triggering user message, which is acceptable. `ConversationView::observations()`
exposes the effective observation set, bounded at the last `TurnStart`.

Model drivers translate the interpreted sequence into provider input, rendering
each observation as labeled descriptive content distinct from both the
instruction channel and user-authored messages. Observation consolidation and
boundary handling live in the interpretation, not in the drivers, and a driver
never re-derives them. Observations never acquire instructional authority. How
observations are produced, such as reading the working directory or the current
time, is separate work and is not part of this model.

### Tools

Tool availability is a shared concept understood by model drivers. A `Tools`
event supplies the complete replacement list with its full tool definitions:
each tool pairs a definition with an availability policy (`immediate` for direct
model exposure, `discoverable` for discovery). An empty list clears available
tools, and a new event is emitted when the effective list changes. The effective
tools are derived from the latest declaration within an invocation's history
boundary, preserving definition order and provider-visible content. Model
drivers translate the effective tools into their provider representation;
executable implementations remain the application's responsibility. The
toolset — however the application assembles tools — supplies this event's data
but is not part of the conversation model. The discovery mechanism is unsettled
and is not part of this model.

### ToolRequest And ToolResponse

`ToolRequest` records that a model requested a tool invocation. It references
its model request and carries the tool name, JSON arguments, and optional opaque
data that may preserve a provider-native call identifier while the portable
contract remains provider-neutral.

`ToolResponse` records the result of one request and references exactly one
`ToolRequest` by its event ID. It contains either a successful result or a typed
failure. A response is appended when it arrives, so response order does not need
to match request order; the caller records responses before invoking the model
again.

These events record semantic facts. They do not prescribe whether tools run
sequentially or concurrently, or when the model is invoked again. The caller
owns that orchestration policy; the current session executes sequentially and
bounds continuation rounds.

### Automation

`Automation` records information contributed by an external or asynchronous actor. It is distinct from `ToolResponse`, which answers a model-requested tool invocation.

## Identity, Order, And Relationships

Durable entities and references use strongly typed UUIDv7 identifiers, for
example `ConversationId` and `ConversationEventId`. One `ConversationEventId`
type covers event identity and every cross-event reference; descriptive fields
such as `model_request_id`, `tool_request_id`, and `turn_id` state what a
reference points to. A `ConversationId` remains distinct because it identifies
the conversation.

Every identifier carries a short type prefix of 1-4 characters followed by an
underscore, then the underlying UUID: conversations use `cnv_`, conversation
events use `evt_`, and assets use `ast_`. The prefixed form is used uniformly
for display, JSON serialization, and filesystem storage keys so an identifier is
self-describing wherever it appears. Parsers continue to accept an unprefixed
UUID; no other legacy forms are supported.

A complete `ConversationEvent` owns its ID, conversation ID, timestamp, and
payload. Event construction assigns the ID and timestamp and receives the
conversation ID; the store preserves them and restores the original identity and
timestamp on load. The storage record holds a position, a schema version, and
the complete event, but position and schema version are private storage
concerns: the store guarantees commit order and callers use event IDs.

Identity and order serve different purposes:

- the conversation ID identifies the conversation to which the event belongs
- the event ID provides stable identity and is the reference type
- the timestamp records observed wall-clock time but does not determine order
- typed references express semantic relationships

The store assigns each event a monotonically increasing stream position for
authoritative replay order, but that position is a private storage concern.
Accepted events validate that referenced events exist in the same conversation
and have the expected type; reconstruction performs the same validation on the
whole history. Callers reference events by their IDs, never their positions.

The store rejects an appended event that belongs to another conversation and an
event ID that repeats one already committed, so a successful append always
leaves a readable conversation and event IDs stay unambiguous.

## Durability And Projection

User input and `TurnStart` are appended before a model attempt. The engine
commits a `ModelRequest` and then invokes the driver with an immutable view of
the conversation bounded by that request's `input_through`. The driver returns a
stream of ordered, nonempty batches limited to `AssistantResponse`,
`ToolRequest`, `ModelResponse`, and `ModelSpecificEvent`. A batch groups events
that must become visible together; single-event batches are the normal case. The
session commits each batch atomically before publishing its events or dispatching
requested work, so readers never observe a partially committed batch. The
consumer controls demand by polling for the next batch; receiving several events
or batches does not represent several model calls. The engine completes the
terminal `ModelResponse` it receives and records its `output_event_ids`; when a
stream ends without a terminal response, the engine records a failed
`ModelResponse` instead. Unknown usage stays unknown rather than being counted
as zero.

Persistence is declared by the event. `ModelSpecificEvent` carries a policy that
is durable by default, and every other payload is durable;
`ConversationEvent::persistence()` exposes it. The session applies the policy
through its normal event handling: every event receives an identity and
timestamp and reaches live subscribers, and only durable events are appended to
the store. Unpersisted events never enter reconstructed
conversation state or provider input, do not claim model outputs, and do not
trigger tool execution. A driver marks intermediate model output and tool-call
construction progress as unpersisted `ModelSpecificEvent` values, while the
completed assistant response, tool request, model outcome, usage, and failures
remain durable and self-contained. The persisted history must remain sufficient
to replay and continue the conversation without any unpersisted events;
reconstruction and provider input never depend on them.

Event construction assigns identity and timestamp. The append boundary preserves
them and the store assigns positions privately. The session records the terminal
turn outcome as `TurnEnd`:

- a response with `complete` ends the turn with its outcome
- a response with `continue` keeps the turn open
- a stream ending without a terminal response fails the turn

Completed semantic events already yielded remain valid conversation facts.
Appended events are not rolled back.

This supersedes the earlier contract in which a driver emitted session-owned
commands and lifecycle facts and the driver-owned invocation record carried
`ModelInvocationId` provenance. A caller that needs the complete model output
can collect the stream. Recovery reconciles requests without outcomes; replaying
history alone must not execute them.

The Conversation Log remains the source for local reconstruction, portable
continuation, and provider replay where supported.

## System Boundary

The conversation model deliberately excludes:

- provider request construction and transport
- raw provider events
- provider transport diagnostics
- tool execution policy
- retry and scheduling policy
- CLI rendering and interactive progress

Those concerns consume, produce, or project conversation events. Model-call and turn lifecycle records do belong in the log, even though they are not ordinary prompt content. Their intended execution boundaries are defined in the [durable execution plan](plans/execute-commands-durably.md).
