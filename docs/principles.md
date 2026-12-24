# Principles

Use these principles to choose between reasonable approaches. They describe what
matters; [architecture](architecture.md) describes the concepts and boundaries
that put them into practice. The [development standards](development-standards.md)
give concrete coding conventions.

## Building understandable software

Apply these priorities in order: readability and understandability, correctness
through strong types, then simplicity.

### Understand the concepts

Ask “What is this?” before “Where does the code belong?” Describe each
concept in one sentence using the language of the problem, without naming
a caller or module. Explain how the concepts relate and what distinction
in the problem makes each one necessary.

A turn is the work of responding to a request. A model call is one attempt
to obtain a response from a model. A single turn can span several calls
when a model asks for a tool result. Completing a call can leave the turn
unfinished.

A requirement can reveal a concept the existing code has never named.
It can also reveal two names for the same thing. Moving code between
existing modules leaves both questions open.

### Design top down

Start at the highest level affected by a requirement. Identify the decision
that changes, who owns it, and what other components need from that owner.
Access to the data needed for a decision gives a component no special claim
to that responsibility.

Define clear interfaces and package responsibilities that let a reader understand
a concept before exploring its implementation. Make the important relationships
and dependency boundaries visible. Reveal detail progressively: the system's
shape, a component's contract, then its mechanics.

### Preserve conceptual integrity

Describe what an abstraction represents without recounting the request that
introduced it. When a requirement no longer fits, ask whether the concept has
changed, whether it combines distinct responsibilities, or whether the work
belongs elsewhere. An existing exception may be evidence of a misplaced
responsibility.

Give architecture priority over diff size. Choose the smallest change that
leaves responsibilities in the right place, even when that means revising a
contract and its callers together. For changes that span several components,
plan the whole design and deliver it in steps that each preserve working
behavior and can be verified independently. Keep unrelated cleanup separate.

### Minimize knowledge

Ask what each component needs to know to do its job. Keep implementation
decisions private. When another component owns a decision, pass its result
to the consumer. The consumer should be able to act without reconstructing
how the owner reached it.

For example, a model driver interprets the provider's response and reports
whether the turn should continue. Execution owns the work that follows.
If the provider changes how it signals completion, only its driver should
need to change. Execution should never have to infer completion from
assistant text or the absence of tool requests.

### Give shared concepts one vocabulary

Define each shared concept in its own terms. Translate integration-specific
terms at the integration boundary. Dependencies point inward from each
integration to the shared contract.

Can you explain each shared field and branch without naming a caller?
If you cannot, revisit the concepts before moving the code. A single
caller is a reason to ask the question. What the field means determines
who owns it.

### Let the code explain itself

Use clear names, cohesive responsibilities, and direct control flow to express
what the code does. Refactor when understanding depends on reconstructing intent
from scattered details. The code should carry most of the explanation of its
structure and behavior.

Use documentation for the purpose, tradeoffs, and constraints that the code cannot
adequately express. Keep it connected to the code without maintaining a second
description of every implementation detail.

### Do the work of making it clear

Spend the reasoning effort needed to make the result easy for human collaborators
to understand, assess, and extend. Find the underlying principles and revise the
work until the connections are clear. Saving the author effort by transferring
that work to the reader is not simplicity.

Judge simplicity across the whole change. What can a reader now understand
in isolation? A new layer earns its place when the knowledge it removes
outweighs the extra concepts and interactions a reader must follow.

Use types to enforce meaningful distinctions and invariants. Prefer conventional
representations and direct interfaces. Build for current requirements and
explicitly accepted direction; remove machinery when its reason disappears.

## Building a composable tool

### Follow the Unix approach

Make tog a command-line tool that works well with other tools. Keep operations
focused and their inputs and outputs useful for composition, so users can combine
simple commands into powerful workflows. Prefer capabilities that remain useful
from scripts and pipelines as well as from an interactive terminal.

### Give implementations room behind a shared model

Use a strong shared abstraction to define what an integration receives, what it
may produce, and which guarantees it must preserve. Leave implementation choices
behind that contract so different providers can work naturally without exposing
their mechanics to every caller.

For model drivers, conversation is that shared foundation: history and event
meaning provide the common language, while each driver constructs provider input
and interprets output in its own way. The [conversation architecture](architecture/conversation.md)
defines the concrete ownership and lifecycle boundaries. Flexibility within the
contract must preserve portable meaning.

The conversation is the only durable model input required for correctness. It
must be self-contained with respect to model-visible state: everything visible
to a model is recorded in the conversation or immutably referenced by it.
Provider-native continuation can optimize fidelity, latency, or cost, but it must
never be required; another compatible driver must be able to continue from the
conversation alone.

## Preserve the owner's intent

Distinguish proposals, implementation choices, and explicitly accepted project
decisions. Agent-authored text and merged code do not by themselves establish
agreement with every embedded choice. State proposal, acceptance, and
implementation status in ordinary prose where it matters, and treat an agent's
proposal as a proposal until the owner accepts it.
