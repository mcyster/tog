mod error;
mod id;
mod key;
mod model;
#[cfg(test)]
mod tests;

use std::io;

use tog::conversation::ConversationId;

pub use id::{InvalidSessionId, SessionId};
pub use key::{InvalidUnixSessionKey, SessionKey, UnixSessionKey};
pub use model::Session;

#[derive(Debug)]
pub enum SessionStoreError {
    Io(io::Error),
    CorruptData,
    SessionNotFound(SessionId),
}

pub trait SessionStore {
    fn resolve(&self, key: &SessionKey) -> Result<Session, SessionStoreError>;

    fn adopt(&self, key: &SessionKey, session_id: SessionId) -> Result<Session, SessionStoreError>;

    fn update_current_conversation(
        &self,
        session_id: SessionId,
        conversation_id: Option<ConversationId>,
    ) -> Result<Session, SessionStoreError>;
}
