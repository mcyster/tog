use tog::conversation::ConversationId;

use super::{Session, SessionId, SessionStore, SessionStoreError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[doc(hidden)]
pub enum SessionChange {
    CurrentConversation(ConversationId),
    ClearCurrentConversation,
}

pub struct SessionBuilder<'a, Store: SessionStore> {
    store: &'a Store,
    intended: IntendedSession,
    change: Option<SessionChange>,
}

enum IntendedSession {
    Create,
    Edit(SessionId),
}

impl<'a, Store: SessionStore> SessionBuilder<'a, Store> {
    pub(crate) fn for_create(store: &'a Store) -> Self {
        Self {
            store,
            intended: IntendedSession::Create,
            change: None,
        }
    }

    pub(crate) fn for_edit(store: &'a Store, session_id: SessionId) -> Self {
        Self {
            store,
            intended: IntendedSession::Edit(session_id),
            change: None,
        }
    }

    pub fn current_conversation(mut self, conversation_id: ConversationId) -> Self {
        self.change = Some(SessionChange::CurrentConversation(conversation_id));
        self
    }

    pub fn clear_current_conversation(mut self) -> Self {
        self.change = Some(SessionChange::ClearCurrentConversation);
        self
    }

    pub fn save(self) -> Result<Session, SessionStoreError> {
        match self.intended {
            IntendedSession::Create => self.store.persist_creation(self.change),
            IntendedSession::Edit(session_id) => {
                self.store.persist_modification(session_id, self.change)
            }
        }
    }
}
