#[cfg(test)]
mod tests;

mod execution;
mod service;
mod stream;
mod tools;

use std::sync::Arc;

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use tog_context::toolset::{DiscoveryError, Tool, ToolProvider, Toolset};

const DEFAULT_WAIT_SECONDS: u64 = 30;
const DEFAULT_TIMEOUT_SECONDS: u64 = 30;
const DEFAULT_INLINE_OUTPUT_BYTES: u64 = 64 * 1024;

pub struct ShellToolProvider {
    service: Arc<service::ShellService>,
}

impl ShellToolProvider {
    pub fn new() -> Self {
        Self {
            service: Arc::new(service::ShellService::new()),
        }
    }
}

impl Default for ShellToolProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolProvider for ShellToolProvider {
    fn tools<'discovery>(
        &'discovery self,
    ) -> BoxFuture<'discovery, Result<Toolset, DiscoveryError>> {
        async move {
            let tools: Vec<Box<dyn Tool>> = vec![
                Box::new(tools::ShellExecuteTool::new(Arc::clone(&self.service))),
                Box::new(tools::ShellWaitTool::new(Arc::clone(&self.service))),
                Box::new(tools::ShellCancelTool::new(Arc::clone(&self.service))),
                Box::new(tools::StreamReadTool::new(Arc::clone(&self.service))),
            ];
            Toolset::try_new(tools, Vec::new())
        }
        .boxed()
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ShellExecuteParameters {
    commands: String,
    #[serde(default)]
    shell_context_id: Option<String>,
    #[serde(default)]
    wait_time_seconds: Option<u64>,
    #[serde(default)]
    timeout_seconds: Option<u64>,
    #[serde(default)]
    output_limit_bytes: Option<u64>,
}

#[derive(Debug, JsonSchema, Serialize)]
struct ShellExecuteResult {
    execution_id: String,
    stdout_stream_id: String,
    stderr_stream_id: String,
    output_stream_id: String,
    state: ExecutionSnapshot,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ShellWaitParameters {
    execution_id: String,
    offset: u64,
    #[serde(default)]
    wait_time_seconds: Option<u64>,
    #[serde(default)]
    output_limit_bytes: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ShellCancelParameters {
    execution_id: String,
}

#[derive(Debug, JsonSchema, Serialize)]
struct ShellCancelResult {
    cancelled: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct StreamReadParameters {
    stream_id: String,
    #[serde(default)]
    offset: Option<u64>,
    #[serde(default)]
    limit_bytes: Option<u64>,
    #[serde(default)]
    timeout_seconds: Option<u64>,
}

#[derive(Debug, JsonSchema, Serialize)]
struct StreamReadResult {
    content: String,
    next_offset: u64,
    eof: bool,
}

#[derive(Clone, Debug, JsonSchema, Serialize)]
struct ExecutionSnapshot {
    output: String,
    next_offset: u64,
    output_eof: bool,
    status: ExecutionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_status: Option<ShellExitStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ShellExecutionError>,
}

#[derive(Clone, Copy, Debug, Default, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ExecutionStatus {
    #[default]
    Running,
    Complete,
}

#[derive(Clone, Copy, Debug, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ShellExitStatus {
    Exited { code: i32 },
    Signaled { signal: i32 },
}

#[derive(Clone, Debug, Eq, JsonSchema, PartialEq, Serialize)]
struct ShellExecutionError {
    kind: ShellExecutionErrorKind,
    message: String,
}

#[derive(Clone, Copy, Debug, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ShellExecutionErrorKind {
    TimedOut,
    Cancelled,
    CaptureFailed,
}
