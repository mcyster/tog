use std::error::Error;
use std::fmt::{Display, Formatter};
use std::io;

use super::{ConversationStoreError, InvalidAppend};

impl Display for InvalidAppend {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyBatch => write!(formatter, "an appended event batch must not be empty"),
            Self::WrongConversation { expected, found } => write!(
                formatter,
                "appended event belongs to {found}, expected {expected}"
            ),
            Self::DuplicateEventId { event_id } => write!(
                formatter,
                "appended event repeats the event identifier {event_id}"
            ),
        }
    }
}

impl Error for InvalidAppend {}

impl Display for ConversationStoreError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(id) => write!(formatter, "no conversation found for {id}"),
            Self::Conflict { expected, current } => match (expected, current) {
                (None, Some(current)) => write!(
                    formatter,
                    "expected an empty conversation, found head {current}"
                ),
                (Some(expected), Some(current)) => {
                    write!(formatter, "expected head {expected}, found {current}")
                }
                (expected, current) => write!(
                    formatter,
                    "concurrent write conflict: expected head {expected:?}, found {current:?}"
                ),
            },
            Self::InvalidAppend(error) => Display::fmt(error, formatter),
            Self::InvalidConversation(error) => Display::fmt(error, formatter),
            Self::Io(error) => Display::fmt(error, formatter),
            Self::CorruptData => write!(formatter, "corrupt conversation data"),
        }
    }
}

impl Error for ConversationStoreError {}

impl From<io::Error> for ConversationStoreError {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::InvalidData {
            Self::CorruptData
        } else {
            Self::Io(error)
        }
    }
}

impl From<InvalidAppend> for ConversationStoreError {
    fn from(error: InvalidAppend) -> Self {
        Self::InvalidAppend(error)
    }
}
