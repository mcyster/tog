# Organize tog around enforced crate boundaries

For the goal, boundaries, and remaining choices, start with the
[plan](../plans/organize-crate-boundaries.md). This document provides the detailed design.

Make the important concepts easy to find and enforce their dependencies with a
Cargo workspace. Developers should be able to use tools, conversations, and
model drivers without adopting tog's execution engine, CLI, or server.

This workspace is implemented under `crates/`, and the CLI runs through the
extracted engine with explicitly supplied implementations. The foundation is
split into three crates — `tog-tool`, `tog-conversation`, and
`tog-model-driver` — so each concept's boundaries are compiler-enforced. See
the current [architecture overview](../architecture.md).

## Crate responsibilities

The [workspace overview](../architecture.md#workspace-organization) maps
architectural roles to crates. Keep the shared contracts in the three
foundation crates so consumers can use a tool, conversation, or driver without
bringing in the engine or CLI. Keep each integration's dependencies in its
implementation crate.

## Ownership and dependencies

- `tog-tool` defines tools and toolsets. It has no dependencies on other tog
  crates. `tog_tool::tool` defines an individual tool; `tog_tool::toolset`
  depends on `tool` within the same crate to assemble tools and resolve calls
  by name. An individual tool can be implemented and tested independently of
  toolset construction. See [tools](../tools.md) for construction and
  versioning rules.
- `tog-conversation` defines the durable meaning of a conversation and the
  contracts required to preserve it: the conversation, its events, the
  `ConversationStore`, and the `AssetStore`. It depends on `tog-tool` because
  conversation events can reference tool definitions. Assets can exist
  independently of conversations, but a conversation referencing an asset
  cannot be faithfully reconstructed without it; asset identity and
  persistence are therefore intrinsic to the conversation architecture.
- `tog-model-driver` defines the contract through which a model participates
  in a conversation. It depends on `tog-conversation` and `tog-tool`.
  Conversation event types keep their meaning in `tog-conversation`, including
  model-related events; the driver crate holds the input, output, and error
  types that translate that meaning for a provider.
- `tog-context` resolves the environment independently of the engine and
  concrete integrations.
- `tog-engine` depends on the foundation contracts. Applications supply
  concrete implementations. Engine tests can use concrete integrations.
- Drivers, tool families and stores depend on their foundation contracts.
- Applications select implementations, wire them together and own the async
  runtime.

Put each storage contract with the concept it stores: conversation and asset
contracts belong in `tog-conversation`; a session storage contract, when
needed, belongs in `tog-context`. Persistence formats and filesystem mechanics
belong to the implementation. CLI-specific state can remain within the CLI.

The CLI can choose among storage implementations. The engine must not choose a
filesystem store implicitly or require callers to depend on CLI code to use it.

## Context and execution

Preserve the model described in the
[environment, session, and workspace note](../notes/2026-09-26-environment-session-conversation.md):

- Environment supplies resources and configuration sources.
- Session represents a particular loading of configuration and capabilities.
- Workspace is a view resolved from session configuration and working location.

The application supplies the executable toolset to the engine. The conversation
records the portable toolset definition. Context resolution can change without
moving tool ownership into `tog-context`.

Session and workspace resolution are planned work. The engine's
`ConversationSession` currently coordinates execution.

The [conversation design plan](../plans/conversation-design.md) owns event vocabulary
and the model-driver boundary. The
[durable execution plan](../plans/execute-commands-durably.md) owns execution semantics.
This structural change does not require implementing all planned execution
features or changing event and persistence behavior.

## Extending the workspace

Add a driver, tool family or store in its own implementation crate. Wire it
into the application that uses it. Other integrations should continue to
build without taking on its dependencies.

Introduce another application crate when a second interface needs to compose
the same engine and contracts. For example, a future server could supply its
own configuration and runtime while reusing conversation execution.
