# Repository Guidelines

## Primary Skill

Read and apply [`think`](.agents/skills/think/SKILL.md)
as the primary skill for reasoning, design, and reader-facing writing in this
repository. Use it to understand the intent and underlying principles before
choosing an approach or explaining it, including when revising work after feedback.
Spend the reasoning effort and tokens needed to make the result easy for human
collaborators to understand, assess, and build on. Apply specialist skills
alongside it for their domain and artifact conventions.

## Prose

Apply the [`human-readable`](.agents/skills/human-readable/SKILL.md) skill to all
repository prose: documentation, skills, code comments, user-facing messages, PR
descriptions, and review comments.

## Project Direction

Before choosing an approach to repository work, read
[`docs/principles.md`](docs/principles.md) and
[`docs/architecture.md`](docs/architecture.md), and apply
[`project-documentation`](.agents/skills/project-documentation/SKILL.md).
Consult the plans and architecture topics relevant to the effort, following detail
links when a decision depends on them. Surface conflicts between requested work,
documented direction, and implemented behavior; update affected documentation
when the work changes its meaning.

## Priorities

Follow the ordered priorities and tradeoff guidance in
[`docs/principles.md`](docs/principles.md). Concrete development standards are in
[`docs/development-standards.md`](docs/development-standards.md).

## Top-down Design: Responsibilities Before Mechanics

- Organize the reading path from crate interface to component contract, then implementation and supporting mechanics. For a component defined by a trait, [put the trait first](docs/development-standards.md#put-the-trait-first). Review it alongside a caller. Make the trait apparent at the concrete type and lead the implementation module with `impl Trait for Type` before private helpers.
- Apply the responsibility and encapsulation rules in `docs/development-standards.md` to internal components as well as external APIs.
- Before proposing where code belongs, define each affected concept in one sentence without naming a caller or module. Explain what makes it distinct and how it relates to the others.
- When introducing or changing the conceptual model, present the design in the plan or working proposal and get agreement before implementation. Reuse an agreed model without another approval step.
- Explain who owns each affected decision, why, and what its consumers need to know. Before implementing a significant new or revised component, show its smallest caller-facing interface and one usage example.
- Expose only the concept's operations and read-only attributes. Keep implementation steps private. Private fields, narrower visibility, renamed types, and file splits alone do not establish encapsulation.
- Separate object state from per-operation results. Tool-response schemas, read offsets, excerpts, and presentation limits must not define the underlying object's model.
- Put creation with the responsible creator. Keep process and task machinery behind the contract unless managing that machinery is the concept's purpose.
- Use private fields and immutable accessors for read-only attributes. Expose only the intended capabilities of returned objects.
- Review every exposed method for caller need, conceptual ownership, valid use, and invariant preservation. Fix misplaced responsibilities before completing the change; passing tests is not sufficient.
- Rust mechanics support the object model. They do not replace it. Concrete types can provide strong contracts; neither inheritance nor a trait per type is required.

## Rust Source

- Use descriptive, full-word names for project-defined types, functions, modules, variables, parameters, and generic parameters.
- Do not use project-defined abbreviations or single-letter names.
- Standard Rust and domain terminology such as `std`, `str`, `Ok`, `Err`, `Self`, and `tog` is allowed.
- Do not add comments to Rust source files. Extract complexity into well-named entities instead.
- Make domain values valid by construction: keep fields private, enforce invariants in constructors, and return typed errors rather than panicking or asserting for invalid external input.
- Treat deserialized values as untrusted. If derived deserialization bypasses constructors, validate them when reconstructing the containing domain object.
- Preserve valid external values exactly unless normalization is part of the domain contract; validation may inspect a normalized form without changing the value.
- Use `From` and `from_*` only for infallible conversions; use `TryFrom`, `try_*`, or another clearly fallible constructor when conversion can fail.
- Put conversions on the containing or destination type rather than making inner domain types depend on outer systems.
- Expose contractually readable state through immutable typed accessors, including extension data intended for compatible consumers; do not expose mutation for convenience.
- Use `Option` for absence and `Result` for recoverable failure.
- Make each crate's external API explicit in `src/lib.rs` with named re-exports. Keep implementation modules private. Use public modules only for intentional public namespaces. Do not use wildcard public re-exports. Review public signatures and returned capabilities as part of the API.
- Start types, functions, methods, fields, and modules private. Use `pub(super)` or a specific `pub(in ...)` scope for local callers. Reserve `pub(crate)` for intentional crate-wide contracts and `pub` for external contracts. Do not widen production visibility for tests or rely on a private enclosing module to compensate for excessive visibility. Review every non-private declaration against its intended callers.
- Define components through their responsibility and meaningful operations. Make valid use, ownership, lifetime, and failure behavior understandable from the contract without reading implementation bodies.
- Keep storage, synchronization, task coordination, and allocation choices behind the contract unless the caller owns those responsibilities. A concrete type with private fields can provide a strong contract; do not add traits or wrappers merely for appearance.
- Keep provider-neutral contracts independent of concrete integrations; integrations depend on contracts, never the reverse.
- Classify values by lifetime before designing an API: object-stable values belong to the object, per-operation values are parameters, derived values are not passed twice, and produced values are returned.
- Prefer direct parameters and return values. Add input structs, result wrappers, callbacks, sinks, or streams only for a concrete current requirement.
- Use traits when an independently readable contract provides value; multiple implementations are not required. Justify other generic abstractions by a current need.
- Do not use unsafe Rust.
- Prefer conventional, idiomatic Rust and standard-library facilities when they adequately represent the problem.
- Do not create custom types, abstractions, utilities, or implementations merely to avoid a normal standard-library facility. Domain types must enforce a genuine distinction or invariant.
- Do not recreate established library functionality solely to avoid a dependency.
- Before adding a dependency, explain what the standard library lacks, identify the conventional crate, compare its maintenance and security cost with reasonable standard-library or local implementations, and discuss the choice.
- Use conventional representations unless a requirement forces a specialized one. Document persistent or external unit, encoding, precision, or compatibility requirements before introducing a custom type or dependency for them.

## Structure

- Keep `src/main.rs` limited to application composition and process input or output.
- Organize modules by feature or responsibility, not by generic technical layers.
- Keep module entry points focused on contracts: trait signatures and important type, identifier, and error declarations. Put constructors, validation, conversions, formatting, and other implementation bodies in private child modules.
- Keep identifiers and supporting types alongside their concept. Group implementation blocks by cohesive responsibility; do not create a file per implementation or group unrelated items by technical form. Prefer clarity over indirection. Do not introduce state wrappers, forwarding methods, or extra traits merely to hide private fields.
- Keep the project as a Cargo workspace of focused crates; add a crate only when a concrete requirement justifies a separate package and boundary.
- Keep durable documentation in `docs/`.
- Keep proposal, acceptance, and implementation state clear in ordinary prose.
  An agent's proposal is not an accepted project choice; a merged PR alone does
  not make every embedded choice an enduring decision.
- Capture exploratory ideas in dated notes under `docs/notes/`. Use `docs/plans/`
  for intended changes and state what has been accepted and implemented.

## Tests

- Keep unit tests in a separate `tests.rs` child module alongside the code they test. Declare it with `#[cfg(test)] mod tests;` in the parent module.
- Test observable behavior through the component's contract by default. Test private implementation details only when necessary.
- Use the crate-level `tests/` directory for integration tests and external API validation. Do not widen production visibility for tests.

## Change Discipline

- Make repository changes in a linked git worktree on a branch and submit them through a pull request. Do not commit directly to the default branch.
- Preserve architectural boundaries before minimizing diff size. Make the smallest complete change that puts each responsibility with its owner.
- Treat exploratory ideas and future possibilities as non-requirements until explicitly accepted.
- Do not add speculative compatibility, configuration, abstractions, or extension points.
- When feedback changes ownership, lifetime, output hierarchy, or failure semantics, restate the complete boundary and remove invalid abstractions instead of layering another type onto them.
- When a simpler accepted direction gives up an earlier property, remove the superseded code, tests, and documentation rather than preserving it implicitly.
- Preserve existing behavior unless the task explicitly changes it.
- Add or update tests for observable behavior and validation rules.
- Deliver every change through a pull request: commit, push, and create one, or update the current open pull request. Check that an existing pull request is not already merged before updating it.

## Required Validation

Run all checks inside the Nix development environment:

```console
nix develop --command cargo fmt --check
nix develop --command cargo clippy --all-targets --all-features -- -D warnings
nix develop --command cargo test --all-targets --all-features
```
