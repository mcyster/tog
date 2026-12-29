# First-class observations

Proposal: introduce `Observation` as a first-class conversation concept with
`Observation` and `ObservationRemoved` events, expose the effective observations
through `ConversationView`, and have each model driver translate the interpreted
chronological sequence into model-visible input that describes the current
circumstances.

Status: this PR implements the conversation types, the effective-observations
projection, the interpreted-history boundary (`ConversationView::history()`)
that consolidates observation changes, driver translation of the interpreted
sequence into each provider's input, and the architecture documentation.
Production of specific observations, such as the working directory or current
time, observation-management tools, and any change to `Context` remain out of
scope.

## Outcome

An observation is a durable, descriptive, model-visible fact about the
circumstances in which the agent operates. It has a mandatory non-empty `source`
that records where it came from and serves as its identity, plus `content`.
Establishing an observation appends an `Observation` event; removing it appends
an `ObservationRemoved` event carrying the source. All events remain in history.

`ConversationView` owns the standard interpretation of history and distinguishes
recorded history (`events`), effective state (`instructions`, `observations`,
`tools`), and interpreted history (`history`). The interpreted history is the
chronological model-facing sequence, built by appending only, with observation
changes consolidated at `TurnStart` boundaries. `ConversationView::observations()`
exposes the effective observation set for consumers that need it, bounded at the
last `TurnStart`.

## Why it matters

A conversation takes place in a changing environment. A user may change
directories, navigate to another page, or return days later. These changes happen
independently of the conversation, and the model needs a mechanism to become
aware of them. An `Instruction` is prescriptive, describing how the agent should
behave; an `Observation` is descriptive, describing the circumstances. Recording
observations as events keeps their lifecycle (establish, change, remove) durable
and replayable within the self-contained conversation.

## Scope

In scope: the `Observation` and `ObservationRemoved` conversation types; the
ordered effective-observations projection; the interpreted-history boundary
(`ConversationView::history()`) that consolidates observation changes; driver
translation of the interpreted sequence into each provider's input; tests; and
the conversation event vocabulary in the architecture documentation.

Out of scope (future work): producing working-directory, time, and elapsed-time
observations; observation-management tools; automatic invalidation of historical
tool results; and generic environment or context management frameworks.

## Design

`Observation` has a typed non-empty `ObservationSource` (its identity), and a
`String` `content`. `Observation` events carry an `Observation`; `ObservationRemoved`
events carry an `ObservationSource`. Following the instruction model, the
identity is the source itself, not a separate identifier.

`ConversationView::history()` returns the interpreted history as owned
`InterpretedEvent` values, carrying the model-facing content (user, assistant,
tool request and response, model-specific events) plus consolidated observation
changes. The interpretation walks the recorded events, maintains the effective
observations and the observations visible at the previous turn boundary, and uses
`TurnStart` as the boundary that establishes the effective environment for a
turn. At each `TurnStart` it appends newly established and changed observations
and removals for previously visible observations no longer present, and omits
unchanged observations. Changes recorded during an active turn remain pending
until the following `TurnStart`, so multiple model invocations within a turn
operate under a consistent environment. The interpreted history is constructed
exclusively by appending items; observations may follow the triggering user.

`ConversationView::observations()` exposes the effective observation set,
bounded at the last `TurnStart`. `TurnInput::history()` delegates to the view's
interpretation.

Model drivers consume the interpreted history and translate each item to
provider input, rendering `Observation` items as `[Observation] [source]:
content` and `ObservationRemoved` items as `[Observation removed] source`, as
content messages (`user`/`user_input` role), not the instruction channel.
Instructions keep their effective projection and provider-native instruction
channels. The observation rendering is duplicated across drivers; factoring it
out is deferred to a separate cleanup alongside instruction rendering.

### Why observations are a separate concept

Instructions and observations differ in meaning: an instruction prescribes how
the agent should behave, while an observation describes the circumstances in
which it operates. This PR keeps them as distinct event types and does not
introduce a shared abstraction, because the distinction is semantic and the two
concepts are consumed differently by model drivers.

### Relationship to Context

`Context` is an existing named, typed conversation-associated value that
consumers interpret when applicable and that is not automatically model input.
`Observation` overlaps conceptually as a durable record of circumstance, but is a
first-class, model-visible fact that every driver presents by default. This PR
documents the intended distinction and the overlap for discussion; it does not
change `Context`.

## Detail

See the conversation event vocabulary in `docs/architecture/conversation.md` and
the event declarations in `crates/tog-conversation/src/conversation/events/`.