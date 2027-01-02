mod request_store;
#[cfg(test)]
mod tests;
mod tools;

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use tog_tool::{InvalidToolset, StaticToolset, Tool};

const NONCE_BYTE_LENGTH: usize = 16;

pub struct RemoteToolset;

impl RemoteToolset {
    pub fn new_toolset() -> Result<StaticToolset, InvalidToolset> {
        let store = Arc::new(request_store::RequestStore::new());
        let tools: Vec<Box<dyn Tool>> = vec![
            Box::new(tools::TogPingTool::new()),
            Box::new(tools::TogStatusTool::new()),
            Box::new(tools::TogEchoTool::new(Arc::clone(&store))),
            Box::new(tools::TogRequestGetTool::new(store)),
        ];
        StaticToolset::try_new(tools)
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct EmptyParameters {}

#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct EchoParameters {
    message: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct RequestGetParameters {
    id: String,
}

#[derive(Debug, JsonSchema, Serialize)]
pub(super) struct PingResult {
    pong: String,
    time: String,
}

#[derive(Debug, JsonSchema, Serialize)]
pub(super) struct StatusResult {
    time: String,
    uptime_seconds: f64,
    nonce: String,
}

#[derive(Clone, Debug, JsonSchema, Serialize)]
pub(super) struct StoredEchoRequest {
    id: String,
    message: String,
    time: String,
}

pub(super) fn format_rfc3339(instant: OffsetDateTime) -> String {
    instant
        .format(&time::format_description::well_known::Rfc3339)
        .expect("the RFC3339 format should always be valid")
}
