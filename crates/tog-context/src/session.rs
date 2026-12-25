mod builder;
mod error;
mod id;
mod key;
mod model;
#[cfg(test)]
mod tests;

use std::io;

pub use builder::{SessionBuilder, SessionChange};
pub use id::{InvalidSessionId, SessionId};
pub use key::{InvalidUnixSessionKey, SessionKey, UnixSessionKey};
pub use model::Session;

#[derive(Debug)]
pub enum SessionStoreError {
    Io(io::Error),
    CorruptData,
    SessionNotFound(SessionId),
}

#[doc(hidden)]
pub trait SessionPersister {
    fn persist_creation(&self, change: Option<SessionChange>)
    -> Result<Session, SessionStoreError>;

    fn persist_modification(
        &self,
        session_id: SessionId,
        change: Option<SessionChange>,
    ) -> Result<Session, SessionStoreError>;
}

pub trait SessionStore: SessionPersister {
    fn create(&self) -> SessionBuilder<'_, Self>
    where
        Self: Sized,
    {
        SessionBuilder::for_create(self)
    }

    fn edit(&self, id: SessionId) -> SessionBuilder<'_, Self>
    where
        Self: Sized,
    {
        SessionBuilder::for_edit(self, id)
    }

    fn get(&self, id: SessionId) -> Result<Option<Session>, SessionStoreError>;

    fn find(&self, key: &SessionKey) -> Result<Option<Session>, SessionStoreError>;

    fn adopt(&self, key: &SessionKey, id: SessionId) -> Result<(), SessionStoreError>;
}

pub fn get_or_create<Store: SessionStore>(
    store: &Store,
    key: &SessionKey,
) -> Result<Session, SessionStoreError> {
    if let Some(session) = store.find(key)? {
        return Ok(session);
    }
    let created = store.create().save()?;
    store.adopt(key, created.id())?;
    Ok(created)
}
