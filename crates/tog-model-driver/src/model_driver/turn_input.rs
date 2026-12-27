use tog_conversation::{
    Conversation, ConversationEvent, ConversationEventId, ConversationView, ConversationViewError,
    Instruction, effective_instructions, latest_tools,
};
use tog_tool::ToolsetDefinition;

pub struct TurnInput<'conversation> {
    conversation: ConversationView<'conversation>,
    model_request_id: ConversationEventId,
    input_through: ConversationEventId,
}

impl<'conversation> TurnInput<'conversation> {
    pub fn new(
        conversation: &'conversation dyn Conversation,
        model_request_id: ConversationEventId,
        input_through: ConversationEventId,
    ) -> Self {
        Self {
            conversation: ConversationView::new(conversation),
            model_request_id,
            input_through,
        }
    }

    pub fn events(&self) -> Result<&[ConversationEvent], ConversationViewError> {
        self.conversation.events_through(self.input_through)
    }

    pub fn tools(&self) -> Result<Option<&ToolsetDefinition>, ConversationViewError> {
        Ok(latest_tools(self.events()?))
    }

    pub fn instructions(&self) -> Result<Vec<&Instruction>, ConversationViewError> {
        Ok(effective_instructions(self.events()?))
    }

    pub fn model_request_id(&self) -> ConversationEventId {
        self.model_request_id
    }
}
