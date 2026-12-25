use crate::conversation::ConversationId;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConversationSummary {
    conversation_id: ConversationId,
    first_user_text: String,
}

impl ConversationSummary {
    pub fn new(conversation_id: ConversationId, first_user_text: String) -> Self {
        Self {
            conversation_id,
            first_user_text,
        }
    }

    pub fn conversation_id(&self) -> ConversationId {
        self.conversation_id
    }

    pub fn first_user_text(&self) -> &str {
        &self.first_user_text
    }
}
