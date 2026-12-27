use serde::{Deserialize, Serialize};

use tog_conversation::ConversationId;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Session {
    pub current_conversation_id: Option<ConversationId>,
}

impl Session {
    pub fn new() -> Self {
        Self {
            current_conversation_id: None,
        }
    }

    pub fn selecting(conversation_id: ConversationId) -> Self {
        Self {
            current_conversation_id: Some(conversation_id),
        }
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

pub trait SessionKey {
    fn namespace(&self) -> &str;

    fn value(&self) -> &str;
}

#[cfg(test)]
mod tests;
