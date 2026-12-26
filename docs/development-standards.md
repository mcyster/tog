# Development Standards

The root [`AGENTS.md`](../AGENTS.md) translates these standards into concise instructions for coding agents.

The ordered priorities and reasons behind these conventions live in
[principles](principles.md). Use them when a tradeoff is not settled by a rule below.

## Source Code

- Use descriptive, full-word names.
- Do not use single-letter names for project-defined variables, parameters, types, or generic parameters.
- Avoid abbreviations in project-defined names.
- Prefer standard Rust terminology where it is part of the language or ecosystem.
- Express intent through names and small, focused entities rather than source comments.
- Validate external input at the boundary and represent valid values with dedicated types.
- Represent absence with `Option` and recoverable failure with `Result`.
- Keep interfaces minimal and use the narrowest visibility required by their intended callers.
- Keep provider-neutral contracts independent of concrete integrations; integrations depend on contracts, never the reverse.
- Classify values by lifetime before designing an interface: stable values belong to the object, per-operation values are parameters, derived values are not passed twice, and produced values are returned.
- Prefer direct parameters and return values. Introduce input structs, result wrappers, callbacks, sinks, channels, or streams only when a concrete current requirement justifies them.
- Use traits when an independently readable contract provides value. Multiple implementations are not required; keep concrete state and behavior behind the contract.
- Do not use unsafe Rust.

## Conventional Solutions

- Prefer conventional, idiomatic Rust that is readily understood by other Rust developers.
- Use standard-library types, traits, and functions when they adequately represent the problem. Standard-library facilities do not require prior design discussion.
- Do not introduce a custom type, abstraction, utility, or implementation merely to avoid a normal standard-library facility.
- Use strong domain types when they enforce a genuine domain distinction or invariant, not when they duplicate an established general-purpose type.
- Do not recreate established library functionality solely to avoid a dependency.
- Before adding a dependency, explain the capability missing from the standard library, identify the conventional crate, describe its maintenance and security cost, compare it with reasonable standard-library or local implementations, and discuss the choice.
- When requirements do not force a specialized representation, use the conventional representation.
- Document any persistent or external requirement for a specific unit, encoding, precision, or compatibility contract before introducing a custom type or dependency for it.

## Domain Types

- Make invalid domain values unrepresentable through normal construction.
- Keep domain fields private and provide constructors that enforce all invariants.
- Use `Result` and typed errors when construction can fail.
- Do not panic or assert when rejecting invalid external input.
- Preserve valid external values exactly unless normalization is explicitly part of the domain contract. Validation may inspect a normalized form, such as trimming to detect blank text, without changing a valid value.
- Treat deserialized data as untrusted. When derived Serde deserialization bypasses constructors, validate values while reconstructing the containing domain object.
- Use `From` and `from_*` only for infallible conversions. Use `TryFrom`, `try_*`, or another clearly fallible constructor for conversions that can fail.
- Put conversion knowledge on the containing or destination type. Inner domain types must not depend on outer systems that contain, persist, or transport them.
- Expose every contractually readable value through typed, immutable accessors. Do not add mutable accessors merely for convenience.
- Keep extension data readable to compatible consumers while preventing mutation.
- Test constructor invariants, persistence round trips, and reconstruction boundaries.

## Project Structure

- Organize code by feature or responsibility rather than by technical layer.
- Keep the executable entry point thin.
- Keep durable documentation in `docs/`.
- Record only significant choices explicitly accepted by the project owner, and state proposal, acceptance, and implementation status in ordinary prose where it matters. Routine implementation choices belong in the PR. An agent's proposal or a merged PR alone does not establish acceptance of every embedded choice.
- Keep undeveloped possibilities in `docs/ideas.md`. Use `docs/plans/` for shaped directions, making proposal, acceptance, and implementation state clear.
- Before choosing an approach, consult the principles, architecture overview, and relevant plans and topic documents. Follow detail links as needed, surface conflicts, and update documents whose meaning changes.
- Keep the project as a Cargo workspace of focused crates; add a crate only when a concrete requirement justifies a separate package and boundary.

## Crate Interfaces and Visibility

The crate is an enforced boundary. A reader should be able to open `src/lib.rs`
and identify the complete external interface without exploring implementation
modules.

- Keep implementation modules private. Explicitly re-export the intended
  public types, traits, functions, and errors from `lib.rs`.
- Use a public module only when its namespace is intentionally part of the
  external contract. Keep its interface equally explicit.
- Do not use wildcard re-exports for public APIs. Do not expose an implementation
  module merely to make one of its types accessible.
- Treat the types in public signatures and the capabilities returned by public
  methods as part of the external interface. Review these dependencies too.

Start types, functions, methods, fields, and modules private. Widen visibility only
when an intended caller needs access as part of the component's contract.

- Prefer `pub(super)` or a specific `pub(in ...)` scope when access is local.
- Use `pub(crate)` only for an intentional crate-wide contract. A call from a
  parent or sibling module does not by itself justify crate-wide visibility.
- Use `pub` only for the intended external API. Keep internal items restricted even
  when a private module currently prevents external access.
- Do not widen production visibility solely for tests. Place tests where they can
  exercise the contract or access private implementation details.
- Before exposing a helper, ask whether the caller should know that operation
  exists. Moving implementation details across a boundary is not encapsulation.
- Review every non-private declaration against its actual intended callers.
  Do not rely on an enclosing private module to compensate for excessive visibility.

## Responsibility and Encapsulation

Start with the [concepts](principles.md#understand-the-concepts). If the
proposal only moves code, ask what distinction in the problem explains the
move. Consider whether a responsibility belongs to an existing concept,
reveals an unnamed concept, or can disappear altogether. Agree on changes
to the conceptual model before implementation.

In the plan or working proposal, explain which component owns each decision,
why it belongs there, and which results cross the boundary. Check the design
by asking which consumers would need to change if the owner changed how it
reached the same decision.

Design the caller's object model before choosing implementation machinery. For
each significant new or revised component, state what it represents, what it
owns, and what its callers need to observe or do. Show the smallest caller-facing
interface and one short usage example in the working proposal before implementing
its mechanics. This does not require a new document or an extra approval round
when the intended contract is already agreed.

These are implementation requirements, not optional style preferences:

- Model meaningful concepts as cohesive types with clear responsibilities.
  Do not reduce them to passive state containers coordinated by unrelated helpers.
  Plain data records remain appropriate for values and transport.
- Expose only operations and read-only attributes that belong to the concept.
  A helper does not belong on the contract merely because the implementation or
  a neighboring module calls it.
- Keep process creation, task supervision, locks, channels, buffers, and allocation
  choices private unless that mechanism is the component's stated responsibility.
  Internal callers must respect the boundary too.
- Place creation with the component responsible for starting or constructing
  the object. Do not add lifecycle machinery to the returned object's interface
  solely because it is convenient to implement there.
- Separate object state from operation results. Reader offsets, output excerpts,
  response limits, and presentation choices belong to reads or adapters, not to
  the underlying object's state.
- Do not copy a tool's request or response schema into the domain model by default.
  An adapter may combine several domain operations into one convenient tool call.
- Express read-only attributes with private fields and immutable accessors.
  Return a value or reference that grants only the intended capabilities.
  A getter must not expose mutation of internal state merely for convenience.
- Choose Rust ownership and concurrency mechanisms to implement the contract.
  Do not let those mechanisms dictate the caller's object model. Use concrete
  types or traits as appropriate; inheritance and a trait per type are not required.

Private fields, narrower visibility, renamed types, and moving code into child
modules are not sufficient encapsulation. Fix the ownership of responsibilities.
Do not put a facade over a misplaced responsibility and call the design complete.

For example, an execution represents work that has started. Its caller-facing
contract can expose standard output, standard error, combined output, state, and
cancellation. The shell starts that execution. Process spawning and supervision
are implementation mechanics. An output excerpt and its next offset describe a
read, not the execution itself. This example illustrates the boundary; it does
not settle whether observing state also supports waiting.

Before completing a change, review every exposed method and accessor:

1. What caller requirement does it serve?
2. Does the operation or attribute belong to this concept?
3. Can a caller use it correctly without understanding internal machinery?
4. Does it preserve invariants and expose only the intended capabilities?
5. Does its signature distinguish object state from per-operation data?

If any answer is unclear, revise the contract before adding implementation.
Passing tests does not substitute for this review.

## Top-down Design and Readable Contracts

Design and organize code from the caller's perspective. A reader should encounter
the responsibility and contract before the implementation machinery. The
compiler's access rules enforce who can use an item. The source layout determines
what a reader needs to understand first. Both matter.

Reveal detail in this order:

1. Crate responsibility and external interface.
2. Component responsibility, contract, and construction.
3. Implementation of the contract.
4. Supporting types, algorithms, protocol details, and other mechanics.

Define each component through the responsibility it owns and the operations it
provides. A reader should understand its purpose, valid use, ownership, lifetime,
and failure behavior from the contract without studying the implementation.

- Name components for their responsibility, not merely their stored state.
- Expose meaningful operations that preserve the component's invariants.
- Keep storage, synchronization, task coordination, and allocation choices behind
  the boundary unless they are part of the caller's responsibility.
- Make ownership, lifetime, and failure behavior clear through types and method
  signatures. Use explicit names for meaningful behavioral choices.
- A concrete type with private fields and a coherent API can provide a strong
  contract. Do not add a trait or wrapper solely to hide implementation syntax.
- Expose shared ownership, such as `Arc`, only when sharing ownership is part of
  the caller's contract. Its presence alone is not a design defect.

### Put the trait first

When a trait defines a component's behavior, design and review the trait
alongside a caller before choosing how to implement it. This applies even
when the trait has only one implementation.

- Lead the contract module with the trait and the types its signatures use.
  Keep the operations easy to scan. Include a default method body only when
  it expresses behavior that belongs to the contract.
- Check that callers can do their work through the trait. If they need a
  specific implementation after construction, identify which responsibility
  requires it before expanding the trait.
- At the concrete type's declaration, make its role clear. If the name leaves
  doubt, name the trait in a short doc comment with a Rustdoc link.
- In the implementation module, lead with `impl Trait for Type`. Put private
  helpers and low-level operations after it. Keep implementation dependencies
  out of the trait unless callers need to understand them.

Review the change from both directions. Starting at a caller, can you explain
what the operation guarantees and how it can fail without opening a concrete
implementation? Starting at the concrete type, can you find the contract it
fulfills before reading how it stores or processes data?

### Keep the contract visible in the module layout

Present a concept's contract in its module entry point: trait signatures and the
important struct, enum, identifier, and error declarations. Keep implementation
bodies in private child modules under the corresponding module directory.
Readers should be able to understand the concept before opening its mechanics.

Move constructors, validation, conversions, formatting, and other `impl` blocks
out of the contract file. Keep related implementations together by responsibility;
do not create a file per trait implementation or collect unrelated identifiers
and errors merely because they share a technical form.

For example, `conversation/events.rs` declares the event, its identifier, record,
and errors. Within `conversation/events/`, `event.rs` can implement the event and
its identifier (including the identifier's `Display`), `error.rs` can implement
the event error's `Display` and `Error`, and `record.rs` can implement the record.
These filenames illustrate responsibilities, not a mandatory file taxonomy.

Keep a concept's identifiers and supporting declarations alongside that concept.
Child modules can implement parent-declared types without widening field
visibility or adding forwarding methods. Structs and enums already describe
data contracts; they do not need an extra trait just to separate their bodies.

Prefer clarity over indirection. Evaluate each split by whether it improves
understanding; avoid replacing a long file with excessive navigation. Do not
introduce a state wrapper, forwarding methods, or an additional trait merely to
hide private fields. Rust may require state and behavior to be declared separately;
make their relationship apparent rather than duplicating the contract.

## Design Revision

- Treat explored ideas and future possibilities as non-requirements until they are explicitly accepted.
- Require each nontrivial abstraction to trace to a current requirement or accepted invariant.
- When feedback changes ownership, lifetime, output hierarchy, or failure semantics, restate the complete boundary before editing further.
- Remove abstractions that no longer follow from the revised model instead of preserving them through additional wrappers or compatibility layers.
- When an accepted simplification gives up an earlier property, remove that superseded property from code, tests, and authoritative documentation.

## Asynchronous Work

- Prefer asynchronous APIs for potentially long-running network operations.
- Keep async runtime ownership at application boundaries. Reusable library components must not create hidden runtimes.
- Do not block Tokio worker threads with blocking network operations or substantial CPU or filesystem work that can materially delay other tasks.
- Use blocking bridges only at explicit synchronous application boundaries.

## Tests

- Keep unit tests close to the code they test, in a separate `tests.rs` child
  module. Declare it with `#[cfg(test)] mod tests;` in the parent module.
- Test observable behavior through the component's contract by default.
- Test private implementation details only when necessary.
- Use the crate-level `tests/` directory for integration tests and external API
  validation.
- Do not widen production visibility to accommodate tests.

## Required Checks

```console
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
```
