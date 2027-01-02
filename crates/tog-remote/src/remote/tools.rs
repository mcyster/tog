use std::sync::Arc;
use std::time::Instant;

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use schemars::{Schema, schema_for};
use serde_json::Value;
use time::OffsetDateTime;

use tog_tool::{FailureCategory, OperationFailure, Tool, ToolName};

use super::request_store::RequestStore;
use super::{
    EchoParameters, EmptyParameters, NONCE_BYTE_LENGTH, PingResult, RequestGetParameters,
    StatusResult, StoredEchoRequest, format_rfc3339,
};
use crate::random::url_safe_token;

pub(super) struct TogPingTool {
    definition: tog_tool::ToolDefinition,
}

impl TogPingTool {
    pub(super) fn new() -> Self {
        Self {
            definition: tool_definition(
                "tog_ping",
                "Check connectivity to the tog-remote server without side effects. Returns a pong marker and the current server time.",
                schema_for!(EmptyParameters),
                schema_for!(PingResult),
            ),
        }
    }
}

impl Tool for TogPingTool {
    fn definition(&self) -> &tog_tool::ToolDefinition {
        &self.definition
    }

    fn execute<'execute>(
        &'execute self,
        arguments: Value,
    ) -> BoxFuture<'execute, Result<Value, OperationFailure>> {
        async move {
            let _: EmptyParameters = serde_json::from_value(arguments).map_err(|error| {
                invalid_arguments(format!("invalid tog_ping arguments: {error}"))
            })?;
            serde_json::to_value(PingResult {
                pong: "pong".to_owned(),
                time: format_rfc3339(OffsetDateTime::now_utc()),
            })
            .map_err(|error| {
                execution_failed(format!(
                    "the tog_ping result could not be serialized: {error}"
                ))
            })
        }
        .boxed()
    }
}

pub(super) struct TogStatusTool {
    definition: tog_tool::ToolDefinition,
    started: Instant,
}

impl TogStatusTool {
    pub(super) fn new() -> Self {
        Self {
            definition: tool_definition(
                "tog_status",
                "Return the tog-remote server status: the current time, uptime in seconds, and a fresh random nonce.",
                schema_for!(EmptyParameters),
                schema_for!(StatusResult),
            ),
            started: Instant::now(),
        }
    }
}

impl Tool for TogStatusTool {
    fn definition(&self) -> &tog_tool::ToolDefinition {
        &self.definition
    }

    fn execute<'execute>(
        &'execute self,
        arguments: Value,
    ) -> BoxFuture<'execute, Result<Value, OperationFailure>> {
        async move {
            let _: EmptyParameters = serde_json::from_value(arguments).map_err(|error| {
                invalid_arguments(format!("invalid tog_status arguments: {error}"))
            })?;
            let now = OffsetDateTime::now_utc();
            serde_json::to_value(StatusResult {
                time: format_rfc3339(now),
                uptime_seconds: self.started.elapsed().as_secs_f64(),
                nonce: url_safe_token(NONCE_BYTE_LENGTH),
            })
            .map_err(|error| {
                execution_failed(format!(
                    "the tog_status result could not be serialized: {error}"
                ))
            })
        }
        .boxed()
    }
}

pub(super) struct TogEchoTool {
    definition: tog_tool::ToolDefinition,
    store: Arc<RequestStore>,
}

impl TogEchoTool {
    pub(super) fn new(store: Arc<RequestStore>) -> Self {
        Self {
            definition: tool_definition(
                "tog_echo",
                "Store a UTF-8 message on the server and return its stored request identifier, the exact message, and the server timestamp. Retrieve it again with tog_request_get.",
                schema_for!(EchoParameters),
                schema_for!(StoredEchoRequest),
            ),
            store,
        }
    }
}

impl Tool for TogEchoTool {
    fn definition(&self) -> &tog_tool::ToolDefinition {
        &self.definition
    }

    fn execute<'execute>(
        &'execute self,
        arguments: Value,
    ) -> BoxFuture<'execute, Result<Value, OperationFailure>> {
        async move {
            let parameters: EchoParameters =
                serde_json::from_value(arguments).map_err(|error| {
                    invalid_arguments(format!("invalid tog_echo arguments: {error}"))
                })?;
            let stored = self
                .store
                .store(parameters.message, OffsetDateTime::now_utc());
            serde_json::to_value(stored).map_err(|error| {
                execution_failed(format!(
                    "the tog_echo result could not be serialized: {error}"
                ))
            })
        }
        .boxed()
    }
}

pub(super) struct TogRequestGetTool {
    definition: tog_tool::ToolDefinition,
    store: Arc<RequestStore>,
}

impl TogRequestGetTool {
    pub(super) fn new(store: Arc<RequestStore>) -> Self {
        Self {
            definition: tool_definition(
                "tog_request_get",
                "Retrieve a previously stored echo request by its request identifier, including the exact message and the server timestamp.",
                schema_for!(RequestGetParameters),
                schema_for!(StoredEchoRequest),
            ),
            store,
        }
    }
}

impl Tool for TogRequestGetTool {
    fn definition(&self) -> &tog_tool::ToolDefinition {
        &self.definition
    }

    fn execute<'execute>(
        &'execute self,
        arguments: Value,
    ) -> BoxFuture<'execute, Result<Value, OperationFailure>> {
        async move {
            let parameters: RequestGetParameters =
                serde_json::from_value(arguments).map_err(|error| {
                    invalid_arguments(format!("invalid tog_request_get arguments: {error}"))
                })?;
            let stored = self.store.get(&parameters.id).ok_or_else(|| {
                invalid_arguments(format!("unknown request identifier: {}", parameters.id))
            })?;
            serde_json::to_value(stored).map_err(|error| {
                execution_failed(format!(
                    "the tog_request_get result could not be serialized: {error}"
                ))
            })
        }
        .boxed()
    }
}

fn tool_definition(
    name: &str,
    description: &str,
    parameters: Schema,
    result: Schema,
) -> tog_tool::ToolDefinition {
    tog_tool::ToolDefinition::try_new(
        ToolName::try_new(name.to_owned()).expect("the tool name should be valid"),
        Some(description.to_owned()),
        parameters,
        Some(result),
    )
    .expect("the tool definition should be valid")
}

fn invalid_arguments(message: String) -> OperationFailure {
    OperationFailure::try_new(FailureCategory::InvalidArguments, message, None)
        .expect("the invalid-argument message should be valid")
}

fn execution_failed(message: String) -> OperationFailure {
    OperationFailure::try_new(FailureCategory::ExecutionFailed, message, None)
        .expect("the execution failure message should be valid")
}
