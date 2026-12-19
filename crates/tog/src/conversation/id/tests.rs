use std::str::FromStr;

use super::{ConversationId, InvalidConversationId};

#[test]
fn conversation_identifier_round_trips_through_its_display_and_storage_forms() {
    let conversation_id = ConversationId::new();

    assert_eq!(conversation_id.to_string(), conversation_id.storage_key());
    let reparsed = ConversationId::from_str(&conversation_id.storage_key())
        .expect("the displayed conversation identifier should parse back");
    assert_eq!(reparsed, conversation_id);
}

#[test]
fn conversation_identifier_accepts_an_unprefixed_uuid() {
    let uuid_text = uuid::Uuid::now_v7().simple().to_string();

    let reparsed = ConversationId::from_str(&uuid_text)
        .expect("an unprefixed uuid should parse as a conversation identifier");

    assert_eq!(reparsed.to_string(), format!("cnv_{uuid_text}"));
}

#[test]
fn conversation_identifier_rejects_unknown_text() {
    let error =
        ConversationId::from_str("not-a-conversation").expect_err("the text should be rejected");

    assert!(matches!(error, InvalidConversationId { .. }));
}

#[test]
fn conversation_identifier_serializes_to_its_display_representation_and_round_trips() {
    let conversation_id = ConversationId::new();

    let serialized = serde_json::to_value(conversation_id)
        .expect("the conversation identifier should serialize");
    assert_eq!(
        serialized,
        serde_json::Value::String(conversation_id.storage_key())
    );
    let deserialized: ConversationId =
        serde_json::from_value(serialized).expect("the conversation identifier should parse");
    assert_eq!(deserialized, conversation_id);
}
