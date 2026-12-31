# First-class instructions

Proposal: introduce `Instruction` and `InstructionSet` as first-class
conversation concepts. An `Instructions(InstructionSet)` event supplies the
complete, ordered instruction set. `ConversationView::instructions()` exposes
the most recent set within the view's boundary, and each model driver translates
it into its provider's native instruction mechanism.

Status: this model is implemented, refined from the earlier identity-based
design to follow the `Tools(ToolsetDefinition)` pattern. The instruction path —
how `TOG_INSTRUCTION_PATH` selects the files tog looks in — is implemented in
`tog-context`. The CLI now loads resolved files at the start of each turn and
submits the complete set with the user request. The engine reconciles that set
with conversation history. An instruction-management toolset remains subsequent
work.

## Outcome

An instruction is durable model-visible guidance. It has a source that records
where it came from, and content. The source is the instruction's only identity.
An `InstructionSet` is the ordered collection supplied by one `Instructions`
event. A later event replaces the entire effective set, and an empty set clears
previously recorded instructions. All events remain in history, so the full
replacement history is preserved and replayable.

Each model driver renders the ordered instructions of the effective set (bounded
by the invocation's `input_through` event) into its provider's native
system-instruction mechanism, preserving order and source.

## Why it matters

The conversation must be self-contained with respect to model-visible state. An
instruction is such state: it is supplied to the model and must be recorded in
the conversation so a compatible driver can reconstruct the request. Recording
the complete instruction set as an event keeps every replacement durable and
replayable without a separate mutable store.

## Scope

In scope: the `Instruction`, `InstructionSet`, and `Instructions` event; the
latest-instruction-set projection on `ConversationView`; driver translation into
each provider's native mechanism; instruction discovery and loading in
`tog-context`; CLI selection; engine reconciliation through the user-request
builder; tests; and architecture documentation.

Out of scope: instruction-management tools, catalogs, skill discovery, session
changes, and a generic context redesign.

## Design

`Instruction` has a mandatory non-empty `String` `source` and `String`
`content`. `InstructionSet` owns an ordered `Vec<Instruction>` and requires
unique sources. Construction and deserialization enforce both invariants, so an
`InstructionSet` value is valid by construction.

An `Instructions(InstructionSet)` event supplies the complete immutable set. A
subsequent event replaces the entire effective set. An empty set explicitly
clears previous instructions. `ConversationView::instructions()` returns the
most recent set within the view's boundary, mirroring `tools()`. `ModelRequestInput`
delegates to the view.

Each provider accepts system guidance as a single string:

- OpenAI Responses and OpenRouter Responses use the top-level `instructions`
  field.
- OpenRouter chat completions use a leading `system` message.
- Gemini Interactions uses the `system_instruction` field.

The driver renders the ordered set into that string, labeling each instruction
by its source so order and source survive translation.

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
existing regular file to be owned by the user; ignore missing files and symbolic
link instruction files; remove duplicates preserving order. No Git or language-specific knowledge is used. Ownership is
judged against the effective user id of the executing process, read through
`rustix::process::geteuid()`, and an existing file the user does not own is
ignored like a missing one. Ancestor traversal stops at the first unowned
directory. Platform-specific ownership mechanics live in a private module so
Windows can later implement its own ownership semantics without changing the
public contract. Resolution takes an injected ownership lookup through a
`pub(super)` method so the policy (traversal bound, ignoring unowned files)
is tested deterministically without privileges or /etc/passwd; the public
`resolve` supplies the process-based lookup.

`InstructionPath::load` resolves and reads the complete ordered collection. It
returns absolute paths and UTF-8 content. It omits empty and whitespace-only
files. It fails the whole operation if any discovered file cannot be read. The
CLI converts that collection to an
`InstructionSet` and supplies it through the engine user-request builder. The
engine compares it with `ConversationView::instructions()` and atomically records
a changed set before the user event. It records an empty set only when it must
clear an existing set.
