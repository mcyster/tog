mod automation;
mod context;
mod error;
mod event;
mod failure;
mod model;
#[cfg(test)]
mod tests;
mod tool_response;
mod tools;
mod turn_end;
mod turn_start;
mod user;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::conversation::ConversationId;

pub use automation::{Automation, InvalidAutomation};
pub use context::{Context, InvalidContext};
pub use failure::{FailureCategory, InvalidOperationFailure, OperationFailure};
pub use model::{
    AssistantResponse, InvalidAssistantResponse, InvalidModelData, InvalidModelId,
    InvalidModelRequest, InvalidModelResponse, InvalidModelSpecificEvent, InvalidProviderId,
    InvalidToolRequest, InvalidUsage, ModelContinuation, ModelData, ModelEvent, ModelId,
    ModelOutcome, ModelRequest, ModelResponse, ModelSource, ModelSpecificEvent, ProviderId,
    ToolRequest, Usage,
};
pub use tool_response::{InvalidToolOutcome, ToolOutcome, ToolResponse};
pub use tools::{
    InvalidToolDefinition, InvalidTools, InvalidToolsetVersion, Tool, ToolAvailability,
    ToolDefinition, ToolName, Tools, ToolsetVersion,
};
pub use turn_end::{InvalidTurnOutcome, TurnEnd, TurnOutcome};
pub use turn_start::TurnStart;
pub use user::{InvalidUser, User, UserContent};

fn compact_json(value: &Value) -> String {
    serde_json::to_string(value).expect("a JSON value should always serialize")
}

fn one_line_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ConversationEventId(Uuid);

#[derive(Debug)]
pub struct InvalidConversationEventId(uuid::Error);

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ConversationEvent {
    id: ConversationEventId,
    conversation_id: ConversationId,
    #[serde(with = "time::serde::rfc3339")]
    timestamp: OffsetDateTime,
    #[serde(flatten)]
    payload: ConversationEventPayload,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConversationEventPayload {
    User(User),
    TurnStart(TurnStart),
    TurnEnd(TurnEnd),
    AssistantResponse(AssistantResponse),
    ToolRequest(ToolRequest),
    ToolResponse(ToolResponse),
    ModelRequest(ModelRequest),
    ModelResponse(ModelResponse),
    ModelSpecificEvent(ModelSpecificEvent),
    Automation(Automation),
    Context(Context),
    Tools(Tools),
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationEventPersistence {
    #[default]
    Durable,
    Unpersisted,
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidConversationEvent {
    User(InvalidUser),
    TurnEnd(InvalidTurnOutcome),
    AssistantResponse(InvalidAssistantResponse),
    ToolRequest(InvalidToolRequest),
    ToolResponse(InvalidToolOutcome),
    ModelRequest(InvalidModelRequest),
    ModelResponse(InvalidModelResponse),
    ModelSpecificEvent(InvalidModelSpecificEvent),
    Automation(InvalidAutomation),
    Context(InvalidContext),
    Tools(InvalidTools),
}
