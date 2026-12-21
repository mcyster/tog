use std::io;
use std::str::FromStr;

use super::UnixSessionKey;

const SESSION_ID_FIELD: usize = 6;
const START_TIME_FIELD: usize = 22;
const PARENTHESIZED_NAME_SKIP: usize = 2;

impl UnixSessionKey {
    #[cfg(target_os = "linux")]
    pub fn try_from_process() -> io::Result<Self> {
        let self_stat = std::fs::read_to_string("/proc/self/stat")?;
        let session_id = parse_session_id(&self_stat)?;
        let leader_stat = std::fs::read_to_string(format!("/proc/{session_id}/stat"))?;
        let leader_start_time = parse_start_time(&leader_stat)?;
        let boot_id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
        let boot_id = boot_id.trim().to_owned();
        UnixSessionKey::new(session_id, boot_id, leader_start_time).map_err(io::Error::other)
    }

    #[cfg(not(target_os = "linux"))]
    pub fn try_from_process() -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "unix session keys require a Linux kernel",
        ))
    }
}

pub(in crate::session) fn parse_session_id(stat: &str) -> io::Result<u32> {
    parse_stat_field(stat, SESSION_ID_FIELD, "session identifier")
}

pub(in crate::session) fn parse_start_time(stat: &str) -> io::Result<u64> {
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
