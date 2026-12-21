use serde::{Deserialize, Serialize};

use tog::conversation::ConversationId;

use super::SessionId;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Session {
    id: SessionId,
    current_conversation: Option<ConversationId>,
}

impl Session {
    pub fn new(id: SessionId, current_conversation: Option<ConversationId>) -> Self {
        Self {
            id,
            current_conversation,
        }
    }

    pub fn id(&self) -> SessionId {
        self.id
    }

    pub fn current_conversation(&self) -> Option<ConversationId> {
        self.current_conversation
    }
}
