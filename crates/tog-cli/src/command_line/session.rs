use std::io;

use tog_session::SessionKey;

const PARENTHESIZED_NAME_SKIP: usize = 2;
const PARENT_PROCESS_ID_FIELD: usize = 4;
const START_TIME_FIELD: usize = 22;

pub(crate) fn resolve_session_key() -> io::Result<SessionKey> {
    let self_stat = std::fs::read_to_string("/proc/self/stat")?;
    let parent_process_id = parse_stat_field(
        &self_stat,
        PARENT_PROCESS_ID_FIELD,
        "parent process identifier",
    )?;
    let parent_stat = std::fs::read_to_string(format!("/proc/{parent_process_id}/stat"))?;
    let parent_start_time = parse_stat_field(&parent_stat, START_TIME_FIELD, "start time")?;
    let boot_id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let boot_id = boot_id.trim().to_owned();
    let storage_key = format!("unix-shell:{boot_id}:{parent_process_id}:{parent_start_time}");
    SessionKey::new(storage_key).map_err(io::Error::other)
}

fn parse_stat_field(stat: &str, field_number: usize, description: &str) -> io::Result<u64> {
    let fields = stat_fields(stat);
    let value = fields.get(field_index(field_number)).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the process status is missing the {description}"),
        )
    })?;
    value.parse::<u64>().map_err(|_| {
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

#[cfg(test)]
mod tests;
