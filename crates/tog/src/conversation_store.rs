mod error;

use std::io;

use crate::conversation::{Conversation, ConversationEvent, ConversationEventId, ConversationId};

pub trait ConversationStore {
    fn get(&self, id: ConversationId) -> Result<Box<dyn Conversation>, ConversationStoreError>;

    fn append(
        &self,
        id: ConversationId,
        after: Option<ConversationEventId>,
        events: Vec<ConversationEvent>,
    ) -> Result<(), ConversationStoreError>;
}

#[derive(Debug)]
pub enum InvalidAppend {
    EmptyBatch,
    WrongConversation {
        expected: ConversationId,
        found: ConversationId,
    },
    DuplicateEventId {
        event_id: ConversationEventId,
    },
}

#[derive(Debug)]
pub enum ConversationStoreError {
    NotFound(ConversationId),
    Conflict {
        expected: Option<ConversationEventId>,
        current: Option<ConversationEventId>,
    },
    InvalidAppend(InvalidAppend),
    InvalidConversation(crate::conversation::InvalidConversation),
    Io(io::Error),
    CorruptData,
}
