use std::error::Error;
use std::fmt::{Display, Formatter};
use std::io;

use super::SessionStoreError;

impl Display for SessionStoreError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => Display::fmt(error, formatter),
            Self::CorruptData => write!(formatter, "corrupt session data"),
            Self::SessionNotFound(session_id) => {
                write!(formatter, "session {session_id} was not found")
            }
        }
    }
}

impl Error for SessionStoreError {}

impl From<io::Error> for SessionStoreError {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::InvalidData {
            Self::CorruptData
        } else {
            Self::Io(error)
        }
    }
}
