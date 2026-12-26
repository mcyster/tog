# Discover tools for each model invocation

A tool family should be able to supply tools without teaching the engine
how to connect to a service, obtain credentials, or manage shared state.

We agreed on three responsibilities. The current implementation still uses
a public `ToolRegistry`. The interfaces and failure behavior below are proposed.

## Responsibilities

- A **tool** describes one capability and executes a request for it.
- A **tool provider** supplies the tools it can offer now. It owns their
  dependencies and decides how long to keep them.
- A **toolset** binds the definitions offered for one model invocation to
  the implementations that will handle its requests.

The application chooses and configures providers. Each provider takes only
the dependencies it needs. Adding a provider should require changes only to
that integration and application composition.

The shell illustrates why these lifetimes differ. One invocation can start
a process. A later invocation can wait for it or read its output. The shell
provider must keep the same shell service across both discoveries. Each
invocation can still receive a different toolset.

## Discover once and dispatch against the same toolset

Before each model invocation, collect the tools from the configured providers.
Use the resulting toolset for both the conversation declaration and every
request the engine dispatches from that invocation. Never rediscover a tool
by name while handling a request. A new provider could offer the same name
against a different account.

Keep the existing [conversation contract](../architecture/conversation.md).
Record a `Tools` event only when the effective declaration changes. Omit an
initial empty declaration. Record an empty declaration when the last tool
disappears. Even if the definitions are unchanged, use the newly discovered
implementations for the new invocation.

A stable binding does not guarantee continued access. If a service revokes
access, report the execution failure. Keep credentials and executable objects
out of the conversation. Replaying history must never trigger discovery or
execution.

## First implementation

1. Start with the existing `ExecutableTool` trait as the tool contract.
   Keep `conversation::Tool` as the portable description and availability
   of a tool. This avoids a second executable interface or a format change.
2. Replace `ShellTools::register` with a provider that owns the shared shell
   service. Construct it once where the CLI currently assembles shell tools.
3. Replace the public registry and the definition-only `Toolset` with one
   toolset that produces the portable declaration and dispatches requests.
   Preserve sequential execution and existing request and response handling.
4. Update [tools](../tools.md) and [architecture](../architecture.md) to
   describe the implemented contracts. Remove obsolete registration examples.

Use shell tools and a test provider for this change. Defer remote integrations,
plugin loading, and shared credential infrastructure until a caller needs them.

## Proposed caller interface

These signatures omit Rust lifetime and future details. Discovery and
execution can both be asynchronous.

```rust
trait ExecutableTool {
    fn definition(&self) -> &ToolDefinition;
    async fn execute(&self, arguments: Value) -> Result<Value, OperationFailure>;
}

trait ToolProvider {
    async fn tools(&self) -> Result<Vec<Arc<dyn ExecutableTool>>, DiscoveryError>;
}

trait Toolset {
    fn declaration(&self) -> Tools;
    async fn execute(&self, request: &ToolRequest) -> ToolOutcome;
}
```

The engine keeps one toolset through the call. This sketch shows only
where it uses the toolset.

```rust
let toolset = discover_tools(&providers).await?;
record_if_changed(toolset.declaration()).await?;
let response = invoke_model().await?;
for request in response.requests_to_execute() {
    let outcome = toolset.execute(request).await;
    record_response(request, outcome).await?;
}
```

A provider can return an empty list. If discovery fails or two tools have
the same name, fail before invoking the model. This makes partial discovery
and ambiguous dispatch visible. Preserve the existing unknown-tool outcome
for requests outside the offered set.

## How to verify the boundary

- Add a test provider with its own dependency using only the public contracts.
- Change its implementation between calls while keeping the same definition.
  Verify that the first call uses its original binding for every request.
  The next call must use the new binding without a redundant event.
- Remove the last tool and verify that the conversation records the change.
  Check empty discovery, duplicate names, discovery failure, and unknown names.
- Start a shell command, discover again, then wait and read its output.
  Verify that both invocations share the execution.
