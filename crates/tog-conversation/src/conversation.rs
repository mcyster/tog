mod events;
mod history;
mod id;
mod interpreted;
#[cfg(test)]
mod tests;
mod view;

pub use events::{
    AssistantResponse, Automation, Context, ConversationEvent, ConversationEventId,
    ConversationEventPayload, ConversationEventPersistence, Instruction, InstructionSet,
    InvalidAssistantResponse, InvalidAutomation, InvalidContext, InvalidConversationEvent,
    InvalidConversationEventId, InvalidInstruction, InvalidInstructionSet, InvalidModelData,
    InvalidModelId, InvalidModelRequest, InvalidModelResponse, InvalidModelSpecificEvent,
    InvalidObservation, InvalidObservationSource, InvalidProviderId, InvalidToolOutcome,
    InvalidToolRequest, InvalidTurnOutcome, InvalidUsage, InvalidUser, ModelContinuation,
    ModelData, ModelEvent, ModelId, ModelOutcome, ModelRequest, ModelResponse, ModelSource,
    ModelSpecificEvent, Observation, ObservationRemoval, ObservationSource, ProviderId,
    ToolOutcome, ToolRequest, ToolResponse, TurnEnd, TurnOutcome, TurnStart, Usage, User,
    UserContent,
};
pub use history::{ConversationHistory, InvalidConversation};
pub use id::{ConversationId, InvalidConversationId};
pub use interpreted::InterpretedEvent;
pub use view::{ConversationView, ConversationViewError};

pub trait Conversation {
    fn id(&self) -> ConversationId;

    fn events(&self) -> &[ConversationEvent];
}
