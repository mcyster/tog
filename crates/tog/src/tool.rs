mod definition;
mod failure;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use futures_util::future::BoxFuture;
use schemars::Schema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ToolName(String);

/// The portable definition of a tool.
///
/// The serialized JSON intentionally conforms to the MCP `Tool` schema, so a
/// native Tog tool translates to an MCP tool and back without loss. Field
/// names follow MCP (`inputSchema`, `outputSchema`, `_meta`), and optional or
/// unknown attributes survive round trips. Tog-specific extensions belong in
/// namespaced `_meta` entries. Future changes must preserve this
/// compatibility; a serialized definition must remain usable by MCP clients
/// and servers.
///
/// Reference: MCP specification 2026-07-28, schema, `Tool`
/// <https://modelcontextprotocol.io/specification/2026-07-28/schema#tool>.
///
/// Toolset identity, the toolset version, executable implementations, and
/// runtime authorization stay outside this type.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ToolDefinition {
    name: ToolName,
    #[serde(rename = "inputSchema")]
    input_schema: Schema,
    #[serde(rename = "outputSchema", skip_serializing_if = "Option::is_none")]
    output_schema: Option<Schema>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    _meta: Option<BTreeMap<String, Value>>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

/// An executable capability described by a [`ToolDefinition`].
///
/// A tool is meaningful on its own: it can be defined, implemented, invoked,
/// and tested without belonging to a toolset. Its definition carries the
/// portable description used across conversation events and model drivers.
pub trait Tool: Send + Sync {
    fn definition(&self) -> &ToolDefinition;

    fn execute<'execute>(
        &'execute self,
        arguments: Value,
    ) -> BoxFuture<'execute, Result<Value, OperationFailure>>;
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCategory {
    InvalidArguments,
    UnknownTool,
    TimedOut,
    ExecutionFailed,
    Refusal,
    ContextLimitExceeded,
    Authentication,
    RateLimited,
    InvalidRequest,
    InvalidProviderResponse,
    ProviderFailure,
    Transport,
    StreamInterrupted,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct OperationFailure {
    category: FailureCategory,
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    details: Option<Value>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidToolDefinition {
    EmptyToolName,
    EmptyDescription,
    InputSchemaNotObject,
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidOperationFailure {
    EmptyMessage,
}
