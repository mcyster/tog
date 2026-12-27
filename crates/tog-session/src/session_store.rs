use std::io;

mod error;

use crate::session::Session;
use crate::session_key::SessionKey;

pub trait SessionStore {
    fn get(&self, key: &dyn SessionKey) -> Result<Option<Session>, SessionStoreError>;

    fn save(&self, key: &dyn SessionKey, session: &Session) -> Result<(), SessionStoreError>;
}

#[derive(Debug)]
pub enum SessionStoreError {
    Io(io::Error),
    CorruptData,
}
