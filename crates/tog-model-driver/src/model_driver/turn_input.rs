use tog_conversation::{
    Conversation, ConversationEvent, ConversationEventId, ConversationView, ConversationViewError,
    InstructionSet, InterpretedEvent,
};
use tog_tool::ToolsetDefinition;

pub struct TurnInput<'a> {
    conversation: ConversationView<'a>,
    model_request_id: ConversationEventId,
}

impl<'a> TurnInput<'a> {
    pub fn new(
        conversation: &'a dyn Conversation,
        model_request_id: ConversationEventId,
        input_through: ConversationEventId,
    ) -> Result<Self, ConversationViewError> {
        Ok(Self {
            conversation: ConversationView::through(conversation, input_through)?,
            model_request_id,
        })
    }

    pub fn events(&self) -> &[ConversationEvent] {
        self.conversation.events()
    }

    pub fn tools(&self) -> Option<&ToolsetDefinition> {
        self.conversation.tools()
    }

    pub fn instructions(&self) -> Option<&InstructionSet> {
        self.conversation.instructions()
    }

    pub fn history(&self) -> Vec<InterpretedEvent> {
        self.conversation.history()
    }

    pub fn model_request_id(&self) -> ConversationEventId {
        self.model_request_id
    }
}
