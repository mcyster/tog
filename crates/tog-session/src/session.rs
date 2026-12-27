use std::error::Error;
use std::fmt::{Display, Formatter};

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

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SessionKey {
    storage_key: String,
}

impl SessionKey {
    pub fn new(storage_key: String) -> Result<Self, InvalidSessionKey> {
        if storage_key.is_empty() {
            Err(InvalidSessionKey::Empty)
        } else {
            Ok(Self { storage_key })
        }
    }

    pub fn storage_key(&self) -> &str {
        &self.storage_key
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidSessionKey {
    Empty,
}

impl Display for InvalidSessionKey {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(formatter, "a session key must not be empty"),
        }
    }
}

impl Error for InvalidSessionKey {}

#[cfg(test)]
mod tests;
