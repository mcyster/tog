mod events;
mod history;
mod id;
#[cfg(test)]
mod tests;
mod view;

pub use events::{
    AssistantResponse, Automation, Context, ConversationEvent, ConversationEventId,
    ConversationEventPayload, ConversationEventPersistence, Instruction, InstructionId,
    InstructionUnset, InvalidAssistantResponse, InvalidAutomation, InvalidContext,
    InvalidConversationEvent, InvalidConversationEventId, InvalidInstruction, InvalidInstructionId,
    InvalidModelData, InvalidModelId, InvalidModelRequest, InvalidModelResponse,
    InvalidModelSpecificEvent, InvalidProviderId, InvalidToolOutcome, InvalidToolRequest,
    InvalidTurnOutcome, InvalidUsage, InvalidUser, ModelContinuation, ModelData, ModelEvent,
    ModelId, ModelOutcome, ModelRequest, ModelResponse, ModelSource, ModelSpecificEvent,
    ProviderId, ToolOutcome, ToolRequest, ToolResponse, TurnEnd, TurnOutcome, TurnStart, Usage,
    User, UserContent,
};
pub use history::{ConversationHistory, InvalidConversation};
pub use id::{ConversationId, InvalidConversationId};
pub use view::{ConversationView, ConversationViewError, effective_instructions, latest_tools};

pub trait Conversation {
    fn id(&self) -> ConversationId;

    fn events(&self) -> &[ConversationEvent];
}
