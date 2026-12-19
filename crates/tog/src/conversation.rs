mod events;
mod history;
mod id;
#[cfg(test)]
mod tests;
mod view;

pub use events::{
    AssistantResponse, Automation, Context, ConversationEvent, ConversationEventId,
    ConversationEventPayload, ConversationEventPersistence, FailureCategory,
    InvalidAssistantResponse, InvalidAutomation, InvalidContext, InvalidConversationEvent,
    InvalidConversationEventId, InvalidModelData, InvalidModelId, InvalidModelRequest,
    InvalidModelResponse, InvalidModelSpecificEvent, InvalidOperationFailure, InvalidProviderId,
    InvalidToolDefinition, InvalidToolOutcome, InvalidToolRequest, InvalidTools,
    InvalidTurnOutcome, InvalidUsage, InvalidUser, ModelContinuation, ModelData, ModelEvent,
    ModelId, ModelOutcome, ModelRequest, ModelResponse, ModelSource, ModelSpecificEvent,
    OperationFailure, ProviderId, Tool, ToolAvailability, ToolDefinition, ToolName, ToolOutcome,
    ToolRequest, ToolResponse, Tools, TurnEnd, TurnOutcome, TurnStart, Usage, User, UserContent,
};
pub use history::{ConversationHistory, InvalidConversation};
pub use id::{ConversationId, InvalidConversationId};
pub use view::{ConversationView, latest_tools};

use crate::conversation_event_store::ConversationEventRecord;

pub trait Conversation {
    #[allow(dead_code)]
    fn id(&self) -> ConversationId;

    fn events(&self) -> &[ConversationEventRecord];
}
