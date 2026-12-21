use std::path::PathBuf;
use std::str::FromStr;

use super::{FileSessionStore, record};
use tog::conversation::ConversationId;
use tog_context::session::{
    Session, SessionId, SessionKey, SessionStore, SessionStoreError, UnixSessionKey,
};

const BOOT_ID: &str = "36c6d68c-92e5-41bb-a00e-13b81262ce28";
const CONVERSATION_ID: &str = "cnv_0189a40485ee7ea698f88e8e6d2a83c1";

fn temporary_store() -> FileSessionStore {
    let directory = std::env::temp_dir().join(format!("tog-test-{}", uuid::Uuid::now_v7()));
    FileSessionStore::new(directory).expect("the session store should be created")
}

fn unix_key(session_id: u32, boot_id: &str, leader_start_time: u64) -> UnixSessionKey {
    UnixSessionKey::new(session_id, boot_id.to_owned(), leader_start_time)
        .expect("the session key should be valid")
}

fn conversation_id() -> ConversationId {
    ConversationId::from_str(CONVERSATION_ID).expect("the conversation id should parse")
}

fn session_directory(store: &FileSessionStore, session_id: SessionId) -> PathBuf {
    record::session_path(&store.root_directory, session_id)
        .parent()
        .expect("the session file should have a parent")
        .to_path_buf()
}

fn read_session_at(store: &FileSessionStore, session_id: SessionId) -> Session {
    record::read_session(&record::session_path(&store.root_directory, session_id))
        .expect("the session should be readable")
        .expect("the session should exist")
}

#[test]
fn resolve_creates_a_fresh_session_without_a_selection() {
    let store = temporary_store();
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));

    let session = store.resolve(&key).expect("a session should resolve");

    assert_eq!(session.current_conversation(), None);
    assert_eq!(
        store
            .resolve(&key)
            .expect("the session should resolve")
            .id(),
        session.id()
    );
    assert!(session_directory(&store, session.id()).exists());
}

#[test]
fn resolve_reuses_the_session_for_an_equal_key() {
    let store = temporary_store();
    let first = store
        .resolve(&SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10)))
        .expect("the session should resolve");

    let same_key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let second = store
        .resolve(&same_key)
        .expect("the session should resolve again");

    assert_eq!(
        second.id(),
        first.id(),
        "an equal key must resolve to the same session"
    );
}

#[test]
fn resolve_starts_fresh_when_a_unix_session_id_is_recycled() {
    let store = temporary_store();
    let original_key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let original = store
        .resolve(&original_key)
        .expect("the session should resolve");
    store
        .update_current_conversation(original.id(), Some(conversation_id()))
        .expect("the selection should update");

    let recycled_key = SessionKey::UnixSession(unix_key(1000, "recycled-boot", 10));
    let recycled = store
        .resolve(&recycled_key)
        .expect("the recycled key should resolve");

    assert_ne!(
        recycled.id(),
        original.id(),
        "a recycled unix session id must resolve to a fresh session"
    );
    assert_eq!(
        recycled.current_conversation(),
        None,
        "the fresh session must not carry the previous selection"
    );
    assert_eq!(
        read_session_at(&store, original.id()).current_conversation(),
        Some(conversation_id()),
        "the earlier session must remain available with its selection"
    );
}

#[test]
fn resolve_starts_fresh_for_a_different_session_identifier() {
    let store = temporary_store();
    let first = store
        .resolve(&SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10)))
        .expect("the session should resolve");

    let other_terminal_key = SessionKey::UnixSession(unix_key(2000, BOOT_ID, 10));
    let other = store
        .resolve(&other_terminal_key)
        .expect("the other terminal session should resolve");

    assert_ne!(
        other.id(),
        first.id(),
        "a different session identifier must resolve independently"
    );
}

#[test]
fn resolve_recovers_with_a_fresh_session_when_the_bound_session_is_missing() {
    let store = temporary_store();
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let first = store.resolve(&key).expect("the session should resolve");

    let directory = session_directory(&store, first.id());
    std::fs::remove_dir_all(&directory).expect("the session directory should be removed");

    let recovered = store
        .resolve(&key)
        .expect("the missing session should resolve");

    assert_ne!(
        recovered.id(),
        first.id(),
        "a missing bound session must resolve to a fresh session"
    );
}

#[test]
fn adopt_binds_a_key_to_an_existing_session() {
    let store = temporary_store();
    let original_key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let original = store
        .resolve(&original_key)
        .expect("the session should resolve");

    let new_terminal_key = SessionKey::UnixSession(unix_key(9000, BOOT_ID, 10));
    let fresh = store
        .resolve(&new_terminal_key)
        .expect("the new terminal should start fresh");
    assert_ne!(fresh.id(), original.id());

    let adopted = store
        .adopt(&new_terminal_key, original.id())
        .expect("the adoption should succeed");
    assert_eq!(adopted.id(), original.id());

    let continued = store
        .resolve(&new_terminal_key)
        .expect("the adopted session should resolve");
    assert_eq!(
        continued.id(),
        original.id(),
        "adoption must bind the key to the adopted session"
    );
}

#[test]
fn adopt_reports_a_missing_session() {
    let store = temporary_store();
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));

    let error = store
        .adopt(&key, SessionId::new())
        .expect_err("adopting a missing session must fail");

    assert!(matches!(error, SessionStoreError::SessionNotFound(_)));
}

#[test]
fn update_current_conversation_persists_the_selection() {
    let store = temporary_store();
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let session = store.resolve(&key).expect("the session should resolve");

    store
        .update_current_conversation(session.id(), Some(conversation_id()))
        .expect("the selection should update");

    let reloaded = store.resolve(&key).expect("the session should resolve");
    assert_eq!(reloaded.current_conversation(), Some(conversation_id()));
}

#[test]
fn update_current_conversation_clears_the_selection() {
    let store = temporary_store();
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let session = store.resolve(&key).expect("the session should resolve");
    store
        .update_current_conversation(session.id(), Some(conversation_id()))
        .expect("the selection should update");

    store
        .update_current_conversation(session.id(), None)
        .expect("the selection should clear");

    let reloaded = store.resolve(&key).expect("the session should resolve");
    assert_eq!(reloaded.current_conversation(), None);
}

#[test]
fn corrupt_binding_data_is_reported_as_corruption() {
    let root_directory = std::env::temp_dir().join(format!("tog-test-{}", uuid::Uuid::now_v7()));
    let store = FileSessionStore::new(root_directory.clone()).expect("the store should be created");
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let path = record::binding_path(&root_directory, &key);
    std::fs::create_dir_all(
        path.parent()
            .expect("the binding path should have a parent"),
    )
    .expect("the bindings directory should be created");
    std::fs::write(&path, b"not json").expect("the corrupt binding should be written");

    let error = store.resolve(&key).expect_err("corrupt data must fail");

    assert!(matches!(error, SessionStoreError::CorruptData));
}

#[test]
fn a_binding_with_an_invalid_key_is_reported_as_corruption() {
    let root_directory = std::env::temp_dir().join(format!("tog-test-{}", uuid::Uuid::now_v7()));
    let store = FileSessionStore::new(root_directory.clone()).expect("the store should be created");
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let path = record::binding_path(&root_directory, &key);
    std::fs::create_dir_all(
        path.parent()
            .expect("the binding path should have a parent"),
    )
    .expect("the bindings directory should be created");
    std::fs::write(
        &path,
        br#"{"key":{"unix_session":{"session_id":1000,"boot_id":"","leader_start_time":10}},"session_id":"ses_0189a40485ee7ea698f88e8e6d2a83c1"}"#,
    )
    .expect("the invalid binding should be written");

    let error = store.resolve(&key).expect_err("an invalid key must fail");

    assert!(matches!(error, SessionStoreError::CorruptData));
}
