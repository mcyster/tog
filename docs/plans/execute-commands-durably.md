# Execute work durably from the conversation log

A turn is a unit of work. It starts with `TurnStart` and ends with a matching
`TurnEnd`. One turn can span several model requests and several executions.
The conversation records what happened. The surface that accepted the work
decides whether responsibility for finishing it survives the executor.

Support both a standalone CLI and a single-user daemon with CLI clients.
Both derive pending work and observed outcomes from the committed log.

The common model-request and response lifecycle already exists. The current
session runs a bounded, sequential tool loop; durable dispatch and recovery,
automatic retries, cancellation, and interleaved execution remain direction.

## Principles

Commit intent before starting external work. Publish outcomes and release dependent
work only after committing the relevant events. Select each model attempt's input
from a fixed committed boundary so concurrent arrivals cannot change its meaning.

Keep call completion, tool completion, and turn completion separate. A continuation
requires the preceding call to close and its required tool results to be recorded.
A failed attempt can be retried without rerunning successful tools, and unknown
usage remains unknown.

The log cannot make external side effects transactional. A request without an
outcome may already have executed. Recovery must use idempotency or reconciliation
where available and require explicit handling when a retry would be unsafe.
Ordinary history replay never dispatches work.

## Turn management and execution

Mark accepted this separation on 2026-10-03. Keep two focused responsibilities
inside `tog-engine`; a separate worker process or crate is not required.

| Responsibility | Owns |
| --- | --- |
| Turn management | Stable turn identity, lifecycle, suspension/resumption, scheduling, and retry policy |
| Turn execution (worker) | Model invocations, tool execution, result recording, and determining what work remains |
| Driver | Translation to and from a provider for one model invocation |

Execution reports done, waiting (with an optional wake time), or failed. Turn
management decides when execution runs again and records turn lifecycle events;
it does not interpret tool calls to make scheduling decisions. The driver emits
tool requests, while execution assigns durable deadlines and runs tools.

## Two levels of retry

A turn can take several execution attempts. Each execution attempt can
issue several model requests.

- **Model request retry.** The running executor retries one failed invocation.
  It records a new `ModelRequest` with its own ID and usage accounting.
  `retry_of` points to the failed request. The turn ID and execution attempt
  stay the same. The retry can reuse the original `input_through` boundary.
- **Turn retry.** When the surface permits recovery, turn management starts
  another execution attempt for the same open turn. The turn ID stays the
  same. The executor reads the committed history to decide what remains.
  It can recover even if no model request failed.

For example, suppose a tool result is already recorded. If the next model
call hits a rate limit, the executor can retry that request. If the executor
crashes before making the call, a replacement can retry the turn and make
the call for the first time. Both paths reuse the tool result.

A new model request after a tool result is an ordinary continuation unless
it retries a previous request. Neither retry level authorizes repeating a
tool side effect. How to record execution attempts remains open.

## Who decides whether to continue?

A missing `TurnEnd` tells us the turn is open. The executor may still be
working. Before closing or resuming the turn, establish exclusive authority
over it and check the latest committed state. If ownership is uncertain,
leave the turn alone.

The surface supplies the recovery policy. Turn management applies that policy
and records the decision. Consider two ways to run the same command.

- In the standalone CLI, Ctrl-C requests cancellation. Record the cancellation
  when possible. If the process disappears before it can write an outcome,
  the next CLI invocation can close the orphaned turn as failed before starting
  new work. Report the interruption without guessing whether the user caused it.
- A managed service can accept responsibility for finishing the work. A
  replacement worker can resume the same open turn after checking for
  cancellation and reconciling outstanding work. Losing a client connection
  alone need not cancel work delegated to the service.

Opening a conversation from another surface does not transfer responsibility
for its open turn. A recorded cancellation rules out automatic resumption.
Once a turn ends, a user asking to try again starts a new turn.

The current outcomes are `Succeeded` and `Failed`. Leave the representation
of cancellation and abandonment open. We also need to decide how to establish
ownership across processes before enabling recovery.

## Tool deadlines and uncertain outcomes

Record a response deadline on a tool request before dispatch. It lets later
execution recognize an unanswered request after a process interruption. The
execution timeout limits how long the live executor runs or waits; the recorded
deadline limits how long the request may remain unanswered. These are different
responsibilities, even if their configured durations coincide.

When a recorded deadline passes with no answer, record a correlated tool response
with outcome `unknown`. The operation may already have had its effect. A timeout
or cancellation likewise does not prove an external side effect never happened.
Use recorded results, idempotency, or reconciliation before considering a retry.

Keep competing results and deadline responses from releasing a continuation
twice. Settle the acceptance rule for racing or late responses before enabling
recovery. Persist enough deadline and waiting state that correctness does not
depend on a surviving in-memory timer.

## Boundaries and open choices

Serialize each conversation's append and scheduling decisions under one authority.
Bound concurrency. Keep distributed workers, external brokers, snapshots, and
general graph scheduling outside the initial scope.

Before enabling recovery and retries, settle the storage crash guarantees, handling
of late results, and interrupted calls that already requested tool side effects.
Before enabling suspension, settle its event representation under the same turn ID.
Before enabling cancellation, settle its scope, resumption, and how failed or
cancelled predecessors affect queued turns. These choices change observable behavior
and must not be left to incidental implementation.

Build in slices: verify storage recovery guarantees, then dispatch and dependencies,
then retries, deadlines, and cancellation. Completion means restart and duplicate
notifications preserve eligible work without duplicating scheduling decisions;
partial output and uncertain side effects remain accounted for. This does not
promise exactly-once external effects or deterministic model responses.

For lifecycle fields, an interleaved example, recovery policies, and validation
scenarios, read the [durable-execution design](../designs/execute-commands-durably.md).
For today's executor boundary, read
[conversation architecture](../architecture/conversation.md).
