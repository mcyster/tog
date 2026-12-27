use super::{InvalidUnixSessionKey, UnixSessionKey, parse_session_id, parse_start_time};
use crate::session::SessionKey;

const SAMPLE_STAT: &str = concat!(
    "1234 (bash) S 5678 5678 91011 1024 2048 0 0 0 0 0 0 0 0 20 0 1 0 58240043 8192 ",
    "0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0"
);

fn key(session_id: u32, boot_id: &str, leader_start_time: u64) -> UnixSessionKey {
    UnixSessionKey::new(session_id, boot_id.to_owned(), leader_start_time)
        .expect("the unix session key should be valid")
}

#[test]
fn an_empty_boot_identifier_is_rejected() {
    assert_eq!(
        UnixSessionKey::new(1234, String::new(), 8192),
        Err(InvalidUnixSessionKey::EmptyBootId)
    );
    assert_eq!(
        UnixSessionKey::new(1234, "   ".to_owned(), 8192),
        Err(InvalidUnixSessionKey::EmptyBootId)
    );
}

#[test]
fn a_sample_process_status_exposes_the_session_identifier_and_leader_start_time() {
    assert_eq!(
        parse_session_id(SAMPLE_STAT).expect("the session identifier should parse"),
        91011
    );
    assert_eq!(
        parse_start_time(SAMPLE_STAT).expect("the start time should parse"),
        8192
    );
}

#[test]
fn a_malformed_process_status_reports_a_missing_field() {
    let error = parse_session_id("1234 (bash) S 5678")
        .expect_err("the session identifier should be missing");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn a_unix_session_key_uses_the_unix_session_namespace() {
    assert_eq!(key(91011, "boot-id", 8192).namespace(), "unix-session");
}

#[test]
fn a_unix_session_key_value_is_deterministic_and_includes_verification() {
    let first = key(91011, "boot-id", 8192);
    let second = key(91011, "boot-id", 8192);
    assert_eq!(first.value(), second.value());

    let recycled = key(91011, "boot-id", 999999);
    assert_ne!(first.value(), recycled.value());

    let different_boot = key(91011, "other-boot", 8192);
    assert_ne!(first.value(), different_boot.value());
}

#[cfg(target_os = "linux")]
#[test]
fn discovering_the_key_from_the_process_uses_the_current_unix_session() {
    let key = UnixSessionKey::try_from_process().expect("the key should resolve");
    assert_eq!(key.namespace(), "unix-session");
    assert!(!key.value().is_empty());
}
