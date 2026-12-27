use super::{parse_stat_field, resolve_session_key};

const SAMPLE_STAT: &str = concat!(
    "1234 (bash) S 5678 5678 5678 1024 2048 0 0 0 0 0 0 0 0 20 0 1 0 58240043 8192 ",
    "0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0"
);

#[test]
fn a_sample_process_status_exposes_the_parent_identifier_and_start_time() {
    assert_eq!(
        parse_stat_field(SAMPLE_STAT, 4, "parent process identifier")
            .expect("the parent identifier should parse"),
        5678
    );
    assert_eq!(
        parse_stat_field(SAMPLE_STAT, 22, "start time").expect("the start time should parse"),
        8192
    );
}

#[test]
fn a_malformed_process_status_reports_a_missing_field() {
    let error = parse_stat_field("1234 (bash) S 5678", 22, "start time")
        .expect_err("the start time should be missing");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[cfg(target_os = "linux")]
#[test]
fn resolving_a_session_key_uses_the_invoking_process_identity() {
    let key = resolve_session_key().expect("the session key should resolve");
    let storage_key = key.storage_key();
    assert!(storage_key.starts_with("unix-shell:"), "{storage_key}");
    assert!(storage_key.len() > "unix-shell:".len());
}
