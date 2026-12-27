use std::error::Error;
use std::fmt::{Display, Formatter};
use std::io;
use std::str::FromStr;

use crate::session::SessionKey;

const SESSION_ID_FIELD: usize = 6;
const START_TIME_FIELD: usize = 22;
const PARENTHESIZED_NAME_SKIP: usize = 2;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnixSessionKey {
    session_id: u32,
    boot_id: String,
    leader_start_time: u64,
    value: String,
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
        let value = format!("{session_id}:{boot_id}:{leader_start_time}");
        Ok(Self {
            session_id,
            boot_id,
            leader_start_time,
            value,
        })
    }

    #[cfg(target_os = "linux")]
    pub fn try_from_process() -> io::Result<Self> {
        let self_stat = std::fs::read_to_string("/proc/self/stat")?;
        let session_id = parse_session_id(&self_stat)?;
        let leader_stat = std::fs::read_to_string(format!("/proc/{session_id}/stat"))?;
        let leader_start_time = parse_start_time(&leader_stat)?;
        let boot_id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
        Self::new(session_id, boot_id, leader_start_time).map_err(io::Error::other)
    }

    #[cfg(not(target_os = "linux"))]
    pub fn try_from_process() -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "unix session keys require a Linux kernel",
        ))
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

impl SessionKey for UnixSessionKey {
    fn namespace(&self) -> &str {
        "unix-session"
    }

    fn value(&self) -> &str {
        &self.value
    }
}

fn parse_session_id(stat: &str) -> io::Result<u32> {
    parse_stat_field(stat, SESSION_ID_FIELD, "session identifier")
}

fn parse_start_time(stat: &str) -> io::Result<u64> {
    parse_stat_field(stat, START_TIME_FIELD, "start time")
}

fn parse_stat_field<T: FromStr>(
    stat: &str,
    field_number: usize,
    description: &str,
) -> io::Result<T> {
    let fields = stat_fields(stat);
    let value = fields.get(field_index(field_number)).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the process status is missing the {description}"),
        )
    })?;
    value.parse::<T>().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the process status {description} is not a number"),
        )
    })
}

fn field_index(field_number: usize) -> usize {
    if field_number <= 1 {
        0
    } else {
        field_number - PARENTHESIZED_NAME_SKIP
    }
}

fn stat_fields(stat: &str) -> Vec<&str> {
    let mut fields: Vec<&str> = Vec::new();
    if let Some(open_paren) = stat.find('(') {
        fields.extend(stat[..open_paren].split_whitespace());
        let Some(close_paren) = stat.rfind(')') else {
            return fields;
        };
        if close_paren < open_paren {
            return fields;
        }
        fields.extend(stat[close_paren + 1..].split_whitespace());
    } else {
        fields.extend(stat.split_whitespace());
    }
    fields
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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

#[cfg(test)]
mod tests;
