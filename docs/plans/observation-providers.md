# Supply observations to tog CLI conversations

A user can change directories, return hours later, or reboot the machine between
two requests in the same conversation. Give the model the relevant facts before
it answers. The CLI can sample all three when the user submits a request.

We agreed to introduce `ObservationProvider` for the CLI, starting with directory,
then time, then reboot. The [conversation boundary](../architecture/conversation.md)
already defines how tog records and presents observations. This plan proposes how
to produce them. The directory provider is implemented; the provider API and
sampling policies for time and reboot remain open.

## Start with the directory

This phase is implemented. `tog_engine::ObservationProvider` is the contract: a
provider proposes one observation for its source per request, or proposes
nothing to leave an earlier observation alone. The CLI selects the providers and
registers the working directory provider on every user request through the
additive `user_request().observation_provider(provider)` builder. The engine
samples the registered providers once at submission, compares each proposal with
`ConversationView::observation(source)`, and records only changed observations.
A proposal whose source repeats within one request is rejected before anything
is appended. The engine applies changed instructions, changed observations in
stable provider order, and the user message in one atomic append before
`TurnStart`, and never samples again during the turn, so recorded facts stay
stable across model requests and replay.

The working directory is the directory from which the user invoked tog,
resolved once and shared with instruction discovery. A shell tool changes its
own directory independently; keep those two facts distinct even when their
paths happen to match.

Tests cover a new conversation, a second request in the same directory, a move
between directories with identical instructions, leaving and returning between
requests, and a second model request within one turn.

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
