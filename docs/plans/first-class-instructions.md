# First-class instructions

Proposal: introduce `Instruction` as a first-class conversation concept with
`InstructionSet` and `InstructionUnset` events, expose the ordered effective
instructions through `ConversationView`, and have each model driver translate
them into its provider's native instruction mechanism.

Status: the conversation types, the effective-instructions projection, and
model-driver translation are implemented by this PR. Instruction discovery and
loading through `tog-context` and `TOG_INSTRUCTION_PATH`, and an
instruction-management toolset, remain subsequent PRs.

## Outcome

An instruction is durable model-visible guidance. It has an identity, a source
that records where it came from, and content. Setting an instruction appends an
`InstructionSet` event; unsetting appends an `InstructionUnset` event. The
effective set is derived by replaying events: an `InstructionSet` for a new
identity appends an instruction, for an existing identity replaces its value in
place (preserving position), and an `InstructionUnset` removes the identity.
All events remain in history.

Each model driver renders the ordered effective instructions (bounded by the
invocation's `input_through` event) into its provider's native system-instruction
mechanism, preserving order and source.

## Why it matters

The conversation must be self-contained with respect to model-visible state. An
instruction is such state: it is supplied to the model and must be recorded in
the conversation so a compatible driver can reconstruct the request. Recording
instructions as events keeps their lifecycle (set, replace, unset) durable and
replayable without a separate mutable store.

## Scope

In scope: the `Instruction`, `InstructionSet`, and `InstructionUnset`
conversation types; the ordered effective-instructions projection; driver
translation into each provider's native mechanism; tests; architecture
documentation.

Out of scope (future PRs): filesystem discovery, `TOG_INSTRUCTION_PATH`,
environment variables, instruction-management tools, session changes, and a
generic context redesign.

## Design

`Instruction` has a typed non-empty `InstructionId` (its identity), a `String`
`source` recording provenance, and `String` `content`. `InstructionSet` events
carry an `Instruction`; `InstructionUnset` events carry an `InstructionId`.

The effective instructions are derived in event order:

- `InstructionSet` with an identity already present replaces the entry in place.
- `InstructionSet` with a new identity appends it.
- `InstructionUnset` removes the identity if present.

`ConversationView::instructions()` returns the ordered effective instructions
for the view. Model drivers use `TurnInput::instructions()`, which respects the
invocation's event boundary.

Each provider accepts system guidance as a single string:

- OpenAI Responses and OpenRouter Responses use the top-level `instructions`
  field.
- OpenRouter chat completions use a leading `system` message.
- Gemini Interactions uses the `system_instruction` field.

The driver renders the ordered instructions into that string, labeling each by
its source so order and source survive translation.

## Detail

See the conversation model section in `docs/architecture/conversation.md` and
the event declarations in `crates/tog-conversation/src/conversation/events/`.