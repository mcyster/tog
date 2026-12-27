use std::str::FromStr;

use super::{InvalidMimeType, MimeType};

#[test]
fn mime_type_rejects_empty_values() {
    assert_eq!(MimeType::from_str("\t"), Err(InvalidMimeType));
    assert!(serde_json::from_str::<MimeType>("\" \"").is_err());
}
