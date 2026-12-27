# Organize tog around enforced crate boundaries

Make the important concepts easy to find and enforce their dependencies with a
Cargo workspace. A developer should be able to use conversations and model drivers
without adopting tog's execution engine, CLI, or server.

The direction is now implemented: tog is a Cargo workspace of focused crates under
`crates/`, Cargo enforces the stated dependencies, and the CLI uses the engine with
explicitly supplied implementations. The foundation is split into three crates —
`tog-tool`, `tog-conversation`, and `tog-model-driver` — so each concept's
boundaries are compiler-enforced. Use the
[crate-boundary design](../designs/organize-crate-boundaries.md) and the current
[architecture overview](../architecture.md) when changing these areas. This plan
is not a request to reimplement the earlier proposal.

## Direction

Keep tools in `tog-tool`, conversation meaning and storage contracts in
`tog-conversation`, and the model-driver contract in `tog-model-driver`.
Dependencies point toward contracts: `tog-conversation` depends on `tog-tool`,
`tog-model-driver` depends on both, and neither foundation crate depends on
execution or applications. Give each model-driver provider its own crate,
starting with `tog-driver-openai`. Separate context definition and resolution
(`tog-context`) from execution (`tog-engine`), with concrete tools and local
storage outside the foundation. Applications choose implementations and compose
them.

The foundation crates must not depend on the engine, CLI, or concrete
integrations. Storage contracts stay with the concepts they store; filesystem
formats belong to implementations. Context supplies configuration and
capabilities without taking ownership of execution.

The CLI continues to expose the `tog` executable. A REST server is a future
application boundary, not required work for this split. Do not create empty
crates in anticipation of future capabilities.

## Boundaries and completion

Extract the reusable library and providers first, then move existing responsibilities
into context, execution, tools, and storage. Keep current command behavior, event
semantics, and stored-data compatibility, and update repository guidance when the
workspace was actually introduced.

The split is complete when Cargo enforces these dependencies, a consumer can use
conversations and a model driver without the engine or CLI, and the CLI uses the
engine with explicitly supplied implementations. The foundation split into the
three crates described above is implemented.

Settle the minimal executable-tool interface while establishing its ownership.
Publishing packages is a separate choice.

For the crate responsibility table, dependency rules, and context relationships,
read the [detailed boundary design](../designs/organize-crate-boundaries.md).
For dispatch and recovery semantics, read the
[durable-execution plan](execute-commands-durably.md).