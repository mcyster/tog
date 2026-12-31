# When should a finished build get a turn?

On 2026-12-31 we explored how tog might learn about changes between requests.
Only the [CLI observation providers](../plans/observation-providers.md) are
planned here. The event names, delivery rules and subscriptions below are ideas
to revisit when tog supports asynchronous work.

## Start with what the user asked for

“Start the build” and “start the build and fix any failures” can produce the
same exit code. The second request gives the agent a reason to resume work.
The exit code alone cannot tell us whether to start another turn.

A CLI could discover the result on its next invocation if the executor keeps
it available. A daemon could act as soon as the build finishes. Either runtime
could leave a successful build for the next user turn. If the user asked for
follow-up, the runtime still needs to account for that obligation.

## What belongs in the conversation?

| Question | Possible representation |
| --- | --- |
| What is true now? | An `Observation` gives the current value for a source. |
| What happened? | A completion record identifies a particular build or report. |
| Who wants to hear about it? | A subscription describes the interest and any condition. |
| Does the conversation have work to do? | An `Automation` could request a turn. |
| When can that turn run? | The runtime schedules execution. |

Two builds can finish. Both completions matter even if the latest build status
supersedes the previous observation. If the original tool call is still waiting,
its tool response may be enough. If the tool already returned an execution ID,
the later completion needs a separate path.

One possibility is to use the conversation log for occurrences that belong to
that conversation. An integration could append a named `ExternalEvent` with a
payload such as `{"name":"report.ready","payload":{"report_id":"123"}}`.
A handler could propose an observation, request a turn, do both, or do nothing.
The model driver would never need to interpret `report.ready`. Replaying the
log must not repeat the action.

A GitHub update may interest several conversations. We could route it to those
that subscribed. Sampling the current directory, time or boot needs no such
routing. A provider can read the current value directly.

## The report that arrived twice

Suppose a report runner promises to post back when report 123 is ready. Before
that delivery arrives, the agent calls `report_get` and receives the finished
report. The runner then sends `report.ready` for the first time. Deduplicating
event IDs cannot prevent a redundant turn here. The event is new, but the
agent already has the result.

The Extole AI design separated recording completion from delivering work.
A task result could be fetched before delivery. Delivery could wait for an open
turn to finish, check again, and skip a result the agent had already fetched.
A separate lesson was to avoid repeating a child's tool response in an
automation. The model otherwise received the same answer twice.

For tog, should the runner suppress delivery, should fetching the result satisfy
a subscription, or should both paths share a result identity? A useful test is
to race retrieval against delivery, then retry delivery after a crash. Can we
avoid both a duplicate turn and a lost follow-up without teaching the engine
what a report is?

## Precedents

- [Claude Code](https://code.claude.com/docs/en/sub-agents) delivers background
  results as completion notifications. [Temporal](https://docs.temporal.io/encyclopedia/workflow-message-passing)
  calls an asynchronous message to a running workflow a signal.
- [OpenClaw](https://docs.openclaw.ai/automation/cron-jobs/webhooks) separates
  queuing a system event from the timing of a wake.
- [Pydantic AI](https://pydantic.dev/docs/ai/tools-toolsets/deferred-tools/)
  correlates a deferred result with the original tool call.
