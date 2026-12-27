use std::str::FromStr;

use super::ExecutionId;

#[test]
fn execution_identifiers_parse_from_and_display_their_prefix_form() {
    let identifier = ExecutionId::new();

    assert!(identifier.to_string().starts_with("exec_"));
    assert_eq!(
        ExecutionId::from_str(&identifier.to_string()),
        Ok(identifier)
    );
    assert!(ExecutionId::from_str("stream_foo").is_err());
    assert!(ExecutionId::from_str("exec_not-a-uuid").is_err());
    assert!(ExecutionId::from_str("exec_123").is_err());
}

#[test]
fn execution_identifiers_do_not_repeat() {
    let first = ExecutionId::new();
    let second = ExecutionId::new();

    assert_ne!(first, second);
    assert_ne!(first.to_string(), second.to_string());
}
