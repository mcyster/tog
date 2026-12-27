use crate::{InvalidSessionKey, Session, SessionKey};
use tog_conversation::ConversationId;

#[test]
fn a_session_starts_without_a_selected_conversation() {
    let session = Session::new();
    assert_eq!(session.current_conversation_id, None);
}

#[test]
fn selecting_a_conversation_returns_an_immutable_session_value() {
    let conversation_id = ConversationId::new();
    let session = Session::selecting(conversation_id);
    assert_eq!(session.current_conversation_id, Some(conversation_id));
    assert_eq!(Session::new().current_conversation_id, None);
}

#[test]
fn a_session_round_trips_through_serialization() {
    let conversation_id = ConversationId::new();
    let session = Session::selecting(conversation_id);
    let restored: Session = serde_json::from_str(
        &serde_json::to_string(&session).expect("the session should serialize"),
    )
    .expect("the session should deserialize");
    assert_eq!(restored, session);
}

#[test]
fn an_empty_session_round_trips_through_serialization() {
    let session = Session::new();
    let restored: Session = serde_json::from_str(
        &serde_json::to_string(&session).expect("the session should serialize"),
    )
    .expect("the session should deserialize");
    assert_eq!(restored, session);
}

#[test]
fn a_session_key_rejects_an_empty_storage_key() {
    assert_eq!(
        SessionKey::new(String::new()),
        Err(InvalidSessionKey::Empty)
    );
}

#[test]
fn a_session_key_exposes_its_opaque_storage_key() {
    let key =
        SessionKey::new("unix-shell:boot:123:456".to_owned()).expect("the key should be valid");
    assert_eq!(key.storage_key(), "unix-shell:boot:123:456");
}
