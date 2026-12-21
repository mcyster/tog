use std::io;
use std::path::PathBuf;

use tog::conversation::ConversationId;
use tog_context::session::{Session, SessionId, SessionKey, SessionStore, SessionStoreError};

mod record;

#[cfg(test)]
mod tests;

use crate::private_directory;

use record::{
    binding_path, read_binding, read_session, session_path, write_binding, write_session,
};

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
}

impl SessionStore for FileSessionStore {
    fn resolve(&self, key: &SessionKey) -> Result<Session, SessionStoreError> {
        match read_binding(&binding_path(&self.root_directory, key))? {
            Some(binding) if binding.key == *key => {
                match read_session(&session_path(&self.root_directory, binding.session_id))? {
                    Some(session) => Ok(session),
                    None => self.create_session_for_binding(key),
                }
            }
            _ => self.create_session_for_binding(key),
        }
    }

    fn adopt(&self, key: &SessionKey, session_id: SessionId) -> Result<Session, SessionStoreError> {
        let Some(session) = read_session(&session_path(&self.root_directory, session_id))? else {
            return Err(SessionStoreError::SessionNotFound(session_id));
        };
        write_binding(
            &binding_path(&self.root_directory, key),
            key.clone(),
            session_id,
        )?;
        Ok(session)
    }

    fn update_current_conversation(
        &self,
        session_id: SessionId,
        conversation_id: Option<ConversationId>,
    ) -> Result<Session, SessionStoreError> {
        let Some(session) = read_session(&session_path(&self.root_directory, session_id))? else {
            return Err(SessionStoreError::SessionNotFound(session_id));
        };
        let updated = Session::new(session.id(), conversation_id);
        write_session(&session_path(&self.root_directory, session_id), &updated)?;
        Ok(updated)
    }
}

impl FileSessionStore {
    fn create_session_for_binding(&self, key: &SessionKey) -> Result<Session, SessionStoreError> {
        let session = Session::new(SessionId::new(), None);
        write_session(&session_path(&self.root_directory, session.id()), &session)?;
        write_binding(
            &binding_path(&self.root_directory, key),
            key.clone(),
            session.id(),
        )?;
        Ok(session)
    }
}
