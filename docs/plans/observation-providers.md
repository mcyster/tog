# Supply observations to tog CLI conversations

A user can change directories, return hours later, or reboot the machine between
two requests in the same conversation. Give the model the relevant facts before
it answers. The CLI can sample all three when the user submits a request.

We agreed to introduce `ObservationProvider` for the CLI, starting with directory,
then time, then reboot. The [conversation boundary](../architecture/conversation.md)
already defines how tog records and presents observations. This plan proposes how
to produce them. The provider API and sampling policies remain open.

## Start with the directory

Use the directory from which the user invoked tog. Use the same directory for
instruction discovery. A shell tool can change its own directory independently.
Keep those two facts distinct even when their paths happen to match.

The CLI selects the providers. A provider proposes facts and can decide when a
change matters. The engine owns the append. Compare each candidate with
`ConversationView::observation(source)` and omit identical values. A provider
that offers nothing leaves the previous observation alone.

For a user request, propose the following order.

1. Resolve instructions and sample the providers once.
2. Append changed instructions, changed observations in stable provider order,
   and the user message together.
3. Start the turn with those events inside its input boundary.

Today `ConversationSession` appends the user message at submission and records
`TurnStart` in `invoke()`. Sampling only in `invoke()` would put the directory
after the message it helps explain. Keep the recorded facts stable across tool
calls, further model requests in the turn, and replay.

Test a new conversation, a second request in the same directory, and a move
between directories with identical instructions. Leaving and returning between
requests should add no directory event. Check that a second model request in
one turn does not resample the providers.

## Add time

The clock changes on every read. Decide what the model needs to know before
choosing a refresh rule. A date change matters for “today”. An elapsed interval
may matter for “try again in an hour”. Choose the precision, time zone and
refresh rule with examples. Test the boundary with a controlled clock. Use this
case to decide what prior observation data a provider needs.

## Detect a reboot

Establish a baseline on the first reliable sample. Report a restart only when
two samples support that conclusion. Starting a new tog process proves nothing
about a reboot. Decide how to compare boots on supported systems, what to show
the model, and how to handle an unavailable sample or a different host. Test
each case without rebooting the test machine.

Keep this work in tog. It needs no environment abstraction, daemon, provider
discovery, or event framework. The [discussion of external events](../notes/2026-12-31-observations-and-external-events.md)
explores a separate question about work that finishes between requests.
