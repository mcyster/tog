# First-class instructions

Proposal: introduce `Instruction` as a first-class conversation concept with
`InstructionSet` and `InstructionUnset` events, expose the ordered effective
instructions through `ConversationView`, and have each model driver translate
them into its provider's native instruction mechanism.

Status: the conversation types, the effective-instructions projection, and
model-driver translation are implemented. The instruction path — how
`TOG_INSTRUCTION_PATH` selects the files tog looks in — is implemented in
`tog-context` by this PR. Loading resolved files into the conversation, and an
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
translation into each provider's native mechanism; the instruction path in
`tog-context`; tests; architecture documentation.

Out of scope (future PRs): loading resolved instruction files into the
conversation, reconciling them with the effective set, instruction-management
tools, session changes, and a generic context redesign.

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

### Instruction path in `tog-context`

The instruction path answers where tog looks for instruction files. It is a
`tog_context::instruction_path::InstructionPath` value, exposed through
`Environment::instruction_path()`. It is configuration, not filesystem state:
it owns the search entries and the optional home directory used to expand
`$HOME` references, and `resolve` turns an ordered set of entries plus a
working directory into the ordered list of instruction files present and
owned.

The path comes from `TOG_INSTRUCTION_PATH`. Defaults when unset to the home
instruction file and ancestor `AGENTS.md` files; the default is built from its
constituent entries with `std::env::join_paths()`, so no hardcoded path-list
separator appears in the code. Setting the variable to the empty string
disables instruction loading entirely. Configured values and parsing use
`std::env::split_paths()`, the platform-native path-list parser. Two entry
forms exist:

- a literal path, with `$HOME/` expanded when resolving an entry that
  references it; relative literals resolve against the working directory;
- `@ancestors/<file>`, which expands from the outermost continuously owned
  ancestor of the working directory through the working directory inclusive,
  so each ancestor directory is checked for the named file.

Resolution semantics: process entries in declaration order; require each
existing file to be owned by the user; ignore missing files; remove duplicates
preserving order. No Git or language-specific knowledge is used. Ownership is
judged against the effective user id of the executing process, read through
`rustix::process::geteuid()`, and an existing file the user does not own is
ignored like a missing one. Ancestor traversal stops at the first unowned
directory. Platform-specific ownership mechanics live in a private module so
Windows can later implement its own ownership semantics without changing the
public contract. Resolution takes an injected ownership lookup through a
`pub(super)` method so the policy (traversal bound, ignoring unowned files)
is tested deterministically without privileges or /etc/passwd; the public
`resolve` supplies the process-based lookup.

Loading the resolved files into the conversation, and reconciling that set
against `ConversationView::instructions()` (distinguishing automatically
loaded from explicitly loaded instructions), remain subsequent PRs.