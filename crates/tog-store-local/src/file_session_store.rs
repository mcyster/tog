use std::io;
use std::path::PathBuf;

use tog_context::session::{
    Session, SessionChange, SessionId, SessionKey, SessionPersister, SessionStore,
    SessionStoreError,
};

mod record;

#[cfg(test)]
mod tests;

use crate::private_directory;

use record::{binding_path, read_binding, read_session, write_binding, write_session};

const SESSIONS_DIRECTORY_NAME: &str = "sessions";
const BINDINGS_DIRECTORY_NAME: &str = "bindings";

pub struct FileSessionStore {
    root_directory: PathBuf,
}

impl FileSessionStore {
    pub fn new(root_directory: PathBuf) -> io::Result<Self> {
        private_directory::create(&root_directory)?;
        private_directory::create(&root_directory.join(SESSIONS_DIRECTORY_NAME))?;
        private_directory::create(&root_directory.join(BINDINGS_DIRECTORY_NAME))?;
        Ok(Self { root_directory })
    }

    fn session_path(&self, session_id: SessionId) -> PathBuf {
        record::session_path(&self.root_directory, session_id)
    }
}

impl SessionPersister for FileSessionStore {
    fn persist_creation(
        &self,
        change: Option<SessionChange>,
    ) -> Result<Session, SessionStoreError> {
        let session = Session::new(SessionId::new(), None);
        let updated = apply_change(&session, change);
        write_session(&self.session_path(updated.id()), &updated)?;
        Ok(updated)
    }

    fn persist_modification(
        &self,
        session_id: SessionId,
        change: Option<SessionChange>,
    ) -> Result<Session, SessionStoreError> {
        let Some(current) = read_session(&self.session_path(session_id))? else {
            return Err(SessionStoreError::SessionNotFound(session_id));
        };
        let updated = apply_change(&current, change);
        write_session(&self.session_path(session_id), &updated)?;
        Ok(updated)
    }
}

impl SessionStore for FileSessionStore {
    fn get(&self, id: SessionId) -> Result<Option<Session>, SessionStoreError> {
        Ok(read_session(&self.session_path(id))?)
    }

    fn find(&self, key: &SessionKey) -> Result<Option<Session>, SessionStoreError> {
        let Some(binding) = read_binding(&binding_path(&self.root_directory, key))? else {
            return Ok(None);
        };
        if binding.key != *key {
            return Ok(None);
        }
        Ok(read_session(&self.session_path(binding.session_id))?)
    }

    fn adopt(&self, key: &SessionKey, id: SessionId) -> Result<(), SessionStoreError> {
        let Some(_) = read_session(&self.session_path(id))? else {
            return Err(SessionStoreError::SessionNotFound(id));
        };
        write_binding(&binding_path(&self.root_directory, key), key.clone(), id)?;
        Ok(())
    }
}

fn apply_change(session: &Session, change: Option<SessionChange>) -> Session {
    let current_conversation = match change {
        None => session.current_conversation(),
        Some(SessionChange::CurrentConversation(conversation_id)) => Some(conversation_id),
        Some(SessionChange::ClearCurrentConversation) => None,
    };
    Session::new(session.id(), current_conversation)
}
