use std::error::Error;
use std::fmt::{Display, Formatter};

mod unix;

#[cfg(test)]
pub(in crate::session) use unix::{parse_session_id, parse_start_time};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionKey {
    UnixSession(UnixSessionKey),
}

impl SessionKey {
    pub fn storage_key(&self) -> String {
        match self {
            SessionKey::UnixSession(key) => format!("unix-session:{}", key.session_id()),
        }
    }
}

impl Display for SessionKey {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionKey::UnixSession(key) => write!(formatter, "unix-session:{}", key.session_id()),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct UnixSessionKey {
    session_id: u32,
    boot_id: String,
    leader_start_time: u64,
}

impl UnixSessionKey {
    pub fn new(
        session_id: u32,
        boot_id: String,
        leader_start_time: u64,
    ) -> Result<Self, InvalidUnixSessionKey> {
        if boot_id.trim().is_empty() {
            return Err(InvalidUnixSessionKey::EmptyBootId);
        }
        Ok(Self {
            session_id,
            boot_id,
            leader_start_time,
        })
    }

    pub fn session_id(&self) -> u32 {
        self.session_id
    }

    pub fn boot_id(&self) -> &str {
        &self.boot_id
    }

    pub fn leader_start_time(&self) -> u64 {
        self.leader_start_time
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidUnixSessionKey {
    EmptyBootId,
}

impl Display for InvalidUnixSessionKey {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyBootId => write!(formatter, "the boot identifier must not be empty"),
        }
    }
}

impl Error for InvalidUnixSessionKey {}
