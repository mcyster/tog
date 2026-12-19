use std::str::FromStr;

use super::StreamId;

#[test]
fn stream_identifiers_parse_from_and_display_their_prefix_form() {
    let identifier = StreamId::new();

    assert!(identifier.to_string().starts_with("stream_"));
    assert_eq!(StreamId::from_str(&identifier.to_string()), Ok(identifier));
    assert!(StreamId::from_str("exec_foo").is_err());
    assert!(StreamId::from_str("stream_not-a-uuid").is_err());
    assert!(StreamId::from_str("stream_123").is_err());
}
