# Separate conversation order from log order

A user asks Tog to implement storage. While a tool is running, another user
asks for documentation. The first user then says “Use SQLite instead” and
steers the active turn. Tog must remember all three messages immediately.
The model should see the SQLite request before the documentation request.

This proposal extends the [durable execution plan](execute-commands-durably.md).
It describes a change to the [current conversation contract](../architecture/conversation.md).
The examples use proposed names. No event rename or storage migration is
implied by accepting the separation of responsibilities.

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

## How one conversation grows

Numbers below are illustrative log positions. Persist references by event ID.
The last column lists only additions to the logical conversation at each step.

| Log | Recorded event | Appended to the conversation |
| --- | --- | --- |
| 1 | User A requests storage | — |
| 2 | Turn 1 starts with [1] | Message 1, then turn start |
| 3–5 | Model call requests a tool and ends with continue | Call, tool request, call outcome |
| 6 | User B requests documentation | — |
| 7 | User A requests “Use SQLite instead” | — |
| 8 | Steering requested for turn 1 with [7] | — |
| 9 | Tool returns | Tool result |
| 10 | Turn 1 accepts steering [7] | Message 7 and the steering decision |
| 11–13 | Model answers and completes | Call, answer, call outcome |
| 14 | Turn 1 ends | Turn end |
| 15 | Turn 2 starts with [6] | Message 6, then turn start |

At 8 both messages are pending. At 10 only message 6 remains pending.
At 15 message 6 still carries its original receipt time. A view of turn 1
must never gain message 6, even after restarting or loading the entire log.

### Preserve the prompt prefix for model caching

For every committed prefix A of log B, the conversation derived from A must
be a prefix of the conversation derived from B. A later decision may append
an earlier request. It can never insert it into an already exposed prefix.

Distinguish the log head used for concurrency from the logical position used
for model input. Record each model attempt's inclusive `input_through` before
dispatch. Reconstruct that exact input from the corresponding committed prefix,
including the entire admission decision. A log position that admits several
items must identify the whole batch. A raw comparison of event IDs or
receipt times cannot select it. Reject unknown boundaries. Keep a previous
view unchanged when the log grows.

Consistent order matters even when two orders mean the same thing. If a
driver renders the working directory before the time, replay must preserve
that order. Swapping them can invalidate cache reuse from that point onward.

For the same driver and unchanged configuration, render the same bounded
input identically across restarts. When the conversation grows, preserve
the exact earlier prompt prefix wherever the provider protocol permits.
Replacing instructions or tool definitions can legitimately change the
prefix. The provider decides whether a matching prefix gets a cache hit.

## What admits work

Start with one active turn per conversation and allow multiple producers.
A pending message has no speculative turn ID. A start or steer decision names
the ordered messages it accepts. Reject duplicate claims, invalid references
and attempts to steer a different or closed turn.

| Intent | Decision or outcome |
| --- | --- |
| `UserMessageRequested` | Remains pending until claimed or withdrawn. A surface can submit message and steering intent atomically. |
| `TurnStartRequested`, if dispatch needs it | `TurnStart` selects pending messages and fixes the environment. Automation may start a turn without a user message. |
| `TurnSteerRequested` | `TurnSteered` names the active turn and accepted messages. Admit at a safe continuation point after required tool results. |
| `TurnCancellationRequested` | Stop dispatching new work for that turn once cancellation is accepted. `TurnEnd` records the actual terminal outcome after outstanding work is accounted for. |
| Model or tool call requested | A correlated outcome closes that attempt. A request alone says nothing about whether external work began. |
| Approval or clarification requested | A reply names the outstanding request and authorized responder. It can continue the existing turn without claiming unrelated input. |

A steer cannot alter an already dispatched model call. If cancellation wins
before admission, the steering message remains unclaimed. If steering wins,
the message stays in that turn even if the turn is subsequently cancelled.
Record the disposition of stale requests. Never redirect a targeted steer to
a new turn implicitly. Repeated cancellation of the same turn cannot cancel
its successor. Preserve partial outputs and uncertain external effects.

The surface chooses whether Stop also suspends automatic dispatch, whether to
withdraw pending messages and how to resume. Record any decision needed after
restart. An interrupt-and-replace operation explicitly selects replacement
work. The mere existence of a queued message cannot express that intention.

Keep today's `TurnStart`, `TurnEnd`, `ModelRequest`, `ModelResponse`,
`ToolRequest` and `ToolResponse` names while testing these semantics. Consider
past-tense names such as `ToolCallRequested` separately. A provider tool
request already expresses intent. Add a separate start event only if a caller
needs to distinguish dispatch from receipt.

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

```rust
let pending = log.pending_requests();
let conversation = log.conversation();
let view = ConversationView::through(&conversation, input_through)?;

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
   Test two users, multiple selected messages, unclaimed messages after
   restart, and concurrent writers racing for the same expected head.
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
