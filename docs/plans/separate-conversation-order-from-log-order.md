# Separate conversation order from log order

A user asks Tog to implement storage. While a tool is running, another user
asks for documentation. The first user then says “Use SQLite instead” and
steers the active turn. Tog must remember all three messages immediately.
The model should see the SQLite request before the documentation request.

This proposal extends the [durable execution plan](execute-commands-durably.md).
It describes a change to the [current conversation contract](../architecture/conversation.md).
The design specifies which decisions Tog must record. The event fields below
are proposed additions to the existing vocabulary.

## Three questions about the same work

| Concept | Question | Contract |
| --- | --- | --- |
| `ConversationLog` | What happened, and in what order did Tog record it? | One durable, append-only sequence per conversation. It includes arrivals, decisions and outcomes. |
| `Conversation` | In what order did inputs become part of the work? | A consistent, append-only sequence. Replaying recorded decisions preserves the order of earlier inputs so drivers can reuse the same prompt prefix for model caching. |
| `ConversationView` | What was true at a particular point? | An immutable, inclusive bound on the logical conversation with queries for effective state. |

The store commits batches against an expected log head. It preserves identity,
timestamps and references. Commit order settles races even if two timestamps
are equal. Transient provider progress stays outside durable replay.

Turn management chooses what to accept. It records the decision before
execution relies on it. Replaying the log applies those decisions without
consulting today's scheduler, permissions, clock or filesystem. Replay never
runs tools. Pending work is recoverable from the log. An in-memory index may
accelerate lookup without becoming a second durable queue.

The conversation exposes admitted messages, turn boundaries, model and tool
activity, observations and durable provider events. It retains the identities
of original events. Scheduling requests remain inspectable in the log. Admitting
a message references its original content, author and time exactly once.

The view helps consumers read this sequence. Drivers choose which items matter
to a provider and how to encode them. A driver may use turn boundaries or replay
compatible provider-specific items. It should never have to decide whether a
message was queued, accepted or withdrawn.

## Three decisions that shape a turn

A conversation can have many producers and one active turn. The log records
a `User` message when it arrives. A message can wait without a turn ID.
Turn management records which messages it accepts at two distinct points.

| Event | Decision | What remains fixed |
| --- | --- | --- |
| `TurnStart` | Select the ordered initial `user_messages` and establish the environment through `input_through`. Automation can start with no user messages. | The turn's instructions and observations apply across all its model calls. |
| `ModelRequest` | Fix one attempt's input through `input_through` and explicitly accept any new `steering_messages` in order. | Later arrivals cannot change this attempt's input. |
| `TurnEnd` | Record the actual outcome once execution has accounted for outstanding work. | The turn is closed. Unclaimed messages remain available for a subsequent scheduling decision. |

`TurnSteer` targets an active turn and references pending user messages.
`TurnCancel` targets a turn without requiring a user message. Both express
intent. A surface may append a message and its steering intent atomically.
The next eligible `ModelRequest` records acceptance of steering. `TurnEnd`
records whether cancellation took effect. Neither requires a second acceptance
event.

## How one conversation grows

Numbers below are illustrative log positions. Persist references by event ID.
The last column lists only additions to the logical conversation at each step.

| Log | Recorded event | Appended to the conversation |
| --- | --- | --- |
| 1 | `User` A asks for storage | — |
| 2 | `TurnStart(user_messages=[1], input_through=1)` | Message 1, then turn start |
| 3 | `ModelRequest(turn=2, input_through=2, steering_messages=[])` | First model request |
| 4–5 | `ToolRequest`, then `ModelResponse` with continue | Tool request and call outcome |
| 6 | `User` B asks for documentation | — |
| 7 | `User` A says “Use SQLite instead” | — |
| 8 | `TurnSteer(turn=2, user_messages=[7])` | — |
| 9 | `ToolResponse` | Tool result |
| 10 | `ModelRequest(turn=2, input_through=9, steering_messages=[7])` | Message 7, then second model request |
| 11–12 | `AssistantResponse`, then `ModelResponse` with complete | Answer and call outcome |
| 13 | `TurnEnd(turn=2, outcome=completed)` | Turn end |
| 14 | `TurnStart(user_messages=[6], input_through=13)` | Message 6, then next turn start |

At 8 both messages are pending. Request 10 sees the tool result followed by
“Use SQLite instead”. Only message 6 remains pending. At 14 it retains its
original receipt time. Replaying request 10 must never include message 6,
even after both messages have been accepted.

### Preserve the prompt prefix for model caching

For every committed prefix A of log B, the conversation derived from A must
be a prefix of the conversation derived from B. A later decision may append
an earlier request. It can never insert it into an already exposed prefix.

The expected log head protects concurrent writes. An attempt's inclusive
`input_through` sets the cutoff for previously committed input. The cutoff
alone cannot tell us which pending messages the attempt accepted.

Commit the full `ModelRequest` before dispatch. To construct its input, read
the logical history through the cutoff and append only the ordered steering
messages named by that request. Exclude the request itself. Use this same
operation for live dispatch and replay. Later calls see those messages in
the logical history exactly once, even if an attempt failed. A retry with
no new steering supplies an empty list. Reject an unknown cutoff, a forward
reference or a duplicate claim.

Consistent order matters even when two orders mean the same thing. If a
driver renders the working directory before the time, replay must preserve
that order. Swapping them can invalidate cache reuse from that point onward.

For the same driver and unchanged configuration, render the same bounded
input identically across restarts. When the conversation grows, preserve
the exact earlier prompt prefix wherever the provider protocol permits.
Replacing instructions or tool definitions can legitimately change the
prefix. The provider decides whether a matching prefix gets a cache hit.

## Steering, cancellation and outstanding work

Only accept steering targeted at the active turn. Wait for required tool
results before committing a continuation. Validate the messages against
pending work and the recorded steering intent. If a concurrent append wins,
reload and reconsider before committing the request. Never retarget a steer
to another turn.

Consider two possible endings to the example above.

- **Cancel before request 10.** A `TurnCancel(turn=2)` arrives while the
  tool runs. Once cancellation takes effect, dispatch no further calls for
  that turn. Account for the tool and record `TurnEnd` with the actual outcome.
  Message 7 is still unclaimed. A later `TurnStart` can select it explicitly.
- **Cancel after request 10.** Message 7 already belongs to turn 2, even if
  the provider has yet to answer. Attempt to stop outstanding work, preserve
  partial output and record its outcome. Never enqueue message 7 again just
  because the turn ended in cancellation.

A cancellation request may arrive too late. Repeated cancellation of a closed
turn cannot affect its successor. The application decides whether Stop pauses
automatic dispatch, leaves pending work eligible, or withdraws it. Persist
decisions that must survive restart. Replacing work requires an explicit choice
of the next messages. Queue contents alone cannot express that intent.

A `ToolResponse` answers a `ToolRequest`. An approval or clarification reply
likewise identifies the outstanding request and authorized responder. These
replies can continue the turn without steering it. Reject stale replies and
preserve uncertain external outcomes. Keep `ModelRequest`, `ModelResponse`,
`ToolRequest` and `ToolResponse` as the call vocabulary.

## Environment and PR #68

Apply the latest complete ordered `Instructions` set and the latest observation
per source at `TurnStart`. An empty instruction set clears guidance. Removing
an observation clears only its source. Compare observations with the previous
turn and append only effective changes and removals. A change followed by a
reversion within the interval contributes nothing. Simultaneous changes have
no semantic ordering, but replay must render them deterministically.

Keep the environment fixed across calls in the turn. A new user request may
bring its own instruction set or working directory. Associate those inputs
with the request when they are specific to it. A queued request from another
terminal must never change the active turn's directory. Before supporting
mixed producers, define how a start selects among conflicting environments.
A permission grant answers a particular outstanding request. It does not
silently refresh the turn's general environment.

[PR #68](https://github.com/mcyster/tog/pull/68) introduces source-based
observations and an append-only interpretation at turn boundaries. Keep those
semantics. At revision `dc81db33`, `observations()` uses the last turn start
while `instructions()` reads the latest set in the entire view. Test a second
call after an instruction change and align the model-facing reads. Preserve
a way for the submission path to compare against the latest recorded set,
including changes waiting for the next turn.

Treat `InterpretedEvent` as a transitional implementation detail. Its filtered
vocabulary omits turn boundaries and cannot define the full logical conversation.
Avoid adding scheduling policy to it. Once the conversation supplies logical
order, have drivers traverse that sequence and remove the duplicate projection.
Do not move the scheduler into the observation PR.

## Smallest useful interface

This sketch illustrates the reading path. Exact Rust signatures and the
mapping of existing `ConversationHistory` and `ConversationStore` remain open.
Here `input_for` returns the `ConversationView` ending immediately before the
specified model request, including the messages admitted by that request.

```rust
let pending = log.pending_requests();
let conversation = log.conversation();
let view = conversation.input_for(model_request_id)?;

let instructions = view.instructions();
let observations = view.observations();
for event in view.events() {
    // The driver translates events supported by its provider.
}
```

A turn-specific view can follow if callers need repeated queries about one
turn. Events before the first turn and between turns need no synthetic turn.

## Implementation order and acceptance tests

1. **Finish the observation boundary.** Test changes during a tool loop, a
   following turn without a user, removal, reversion and identical replay.
   Keep the current CLI working. Defer time and directory producers.
2. **Separate log order and logical order.** Start with today's sequential
   executor. Map existing accepted user events and turn references explicitly.
   Test replay of saved logs before changing persisted vocabulary. Require a
   migration decision for any incompatible format change.
3. **Record admission.** Add pending requests, explicit claims and steering.
   Test two users, ordered batches and competing writers. Restart immediately
   before and after request 10. Verify pending messages, then reconstruct
   requests 3 and 10 and a retry without duplicating message 7.
4. **Add asynchronous cancellation and replies.** Test both orders of the
   steer/cancel race, repeated Stop, expired approvals, late tool results
   and recovery before dispatching more work. Decide the CLI's Stop policy
   before enabling automatic continuation.
5. **Verify each driver.** For every prefix in the example, compare incremental
   processing with a fresh replay. Assert prefix preservation, historical
   input stability, provider-specific replay and valid tool call/result pairs.
   Compare the ordered, serialized model inputs across restarts and successive
   calls. Include two observations at one boundary to catch unstable ordering.
   Exclude transport metadata such as request IDs from the comparison.
   Update the architecture and event vocabulary as each slice lands.

The [durable execution design](../designs/execute-commands-durably.md) covers
deadlines, retries and reconciliation. This plan adds no broker, second
persistent queue, new provider protocol or requirement for a daemon.
