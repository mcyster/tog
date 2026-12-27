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
