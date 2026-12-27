use std::io;

mod error;

use crate::session::{Session, SessionKey};

pub trait SessionStore {
    fn get(&self, key: &SessionKey) -> Result<Option<Session>, SessionStoreError>;

    fn save(&self, key: &SessionKey, session: &Session) -> Result<(), SessionStoreError>;
}

#[derive(Debug)]
pub enum SessionStoreError {
    Io(io::Error),
    CorruptData,
}
