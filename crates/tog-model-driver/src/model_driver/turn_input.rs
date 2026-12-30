use tog_conversation::{
    Conversation, ConversationEventId, ConversationView, ConversationViewError, InstructionSet,
};
use tog_tool::ToolsetDefinition;

use super::ModelInputEvent;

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

    pub fn events(&self) -> impl Iterator<Item = ModelInputEvent<'a>> + 'a {
        self.conversation
            .events()
            .iter()
            .filter_map(ModelInputEvent::from_event)
    }

    pub fn tools(&self) -> Option<&ToolsetDefinition> {
        self.conversation.tools()
    }

    pub fn instructions(&self) -> Option<&InstructionSet> {
        self.conversation.instructions()
    }

    pub fn model_request_id(&self) -> ConversationEventId {
        self.model_request_id
    }
}
