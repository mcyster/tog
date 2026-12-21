use std::path::PathBuf;
use std::str::FromStr;

use super::{FileSessionStore, record};
use tog::conversation::ConversationId;
use tog_context::session::{
    Session, SessionId, SessionKey, SessionStore, SessionStoreError, UnixSessionKey, get_or_create,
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
fn find_reports_no_session_for_an_unbound_key() {
    let store = temporary_store();
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));

    assert_eq!(store.find(&key).expect("the lookup should succeed"), None);
}

#[test]
fn get_or_create_creates_and_binds_a_fresh_session() {
    let store = temporary_store();
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));

    let session = get_or_create(&store, &key).expect("a session should resolve");

    assert_eq!(session.current_conversation(), None);
    assert_eq!(
        store.find(&key).expect("the session should be found"),
        Some(session.clone()),
        "get_or_create must leave the key bound to its session"
    );
    assert_eq!(
        session.id(),
        store
            .get(session.id())
            .expect("the session should be readable")
            .expect("the created session should exist")
            .id()
    );
}

#[test]
fn get_or_create_reuses_the_session_for_an_equal_key() {
    let store = temporary_store();
    let first = get_or_create(
        &store,
        &SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10)),
    )
    .expect("the session should resolve");

    let same_key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let second = get_or_create(&store, &same_key).expect("the session should resolve again");

    assert_eq!(
        second.id(),
        first.id(),
        "an equal key must resolve to the same session"
    );
}

#[test]
fn get_or_create_starts_fresh_when_a_unix_session_id_is_recycled() {
    let store = temporary_store();
    let original_key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let original = get_or_create(&store, &original_key).expect("the session should resolve");
    store
        .edit(original.id())
        .current_conversation(conversation_id())
        .save()
        .expect("the selection should update");

    let recycled_key = SessionKey::UnixSession(unix_key(1000, "recycled-boot", 10));
    let recycled = get_or_create(&store, &recycled_key).expect("the recycled key should resolve");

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
    assert_eq!(
        store
            .find(&recycled_key)
            .expect("the recycled session should be found"),
        Some(recycled.clone()),
        "the binding must point at the fresh session after recycling"
    );
}

#[test]
fn get_or_create_starts_fresh_for_a_different_session_identifier() {
    let store = temporary_store();
    let first = get_or_create(
        &store,
        &SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10)),
    )
    .expect("the session should resolve");

    let other_terminal_key = SessionKey::UnixSession(unix_key(2000, BOOT_ID, 10));
    let other =
        get_or_create(&store, &other_terminal_key).expect("the other terminal should resolve");

    assert_ne!(
        other.id(),
        first.id(),
        "a different session identifier must resolve independently"
    );
}

#[test]
fn get_or_create_recovers_with_a_fresh_session_when_the_bound_session_is_missing() {
    let store = temporary_store();
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let first = get_or_create(&store, &key).expect("the session should resolve");

    let directory = session_directory(&store, first.id());
    std::fs::remove_dir_all(&directory).expect("the session directory should be removed");

    let recovered = get_or_create(&store, &key).expect("the missing session should resolve");

    assert_ne!(
        recovered.id(),
        first.id(),
        "a missing bound session must resolve to a fresh session"
    );
}

#[test]
fn get_reports_absence_for_a_never_created_session() {
    let store = temporary_store();

    assert_eq!(
        store
            .get(SessionId::new())
            .expect("the lookup should succeed"),
        None
    );
}

#[test]
fn create_applies_the_requested_selection() {
    let store = temporary_store();

    let session = store
        .create()
        .current_conversation(conversation_id())
        .save()
        .expect("the session should save");

    assert_eq!(session.current_conversation(), Some(conversation_id()));
    assert_eq!(
        store
            .get(session.id())
            .expect("the session should be readable")
            .expect("the created session should exist"),
        session,
        "save must persist the session"
    );
}

#[test]
fn create_without_a_change_starts_without_a_selection() {
    let store = temporary_store();

    let session = store.create().save().expect("the session should save");

    assert_eq!(session.current_conversation(), None);
}

#[test]
fn edit_sets_the_current_conversation() {
    let store = temporary_store();
    let session = get_or_create(
        &store,
        &SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10)),
    )
    .expect("the session should resolve");

    let updated = store
        .edit(session.id())
        .current_conversation(conversation_id())
        .save()
        .expect("the selection should save");

    assert_eq!(updated.id(), session.id());
    assert_eq!(updated.current_conversation(), Some(conversation_id()));
    assert_eq!(
        store
            .get(session.id())
            .expect("the session should be readable")
            .expect("the session should exist")
            .current_conversation(),
        Some(conversation_id()),
        "save must persist the selection"
    );
}

#[test]
fn edit_clears_the_current_conversation() {
    let store = temporary_store();
    let session = get_or_create(
        &store,
        &SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10)),
    )
    .expect("the session should resolve");
    store
        .edit(session.id())
        .current_conversation(conversation_id())
        .save()
        .expect("the selection should save");

    let updated = store
        .edit(session.id())
        .clear_current_conversation()
        .save()
        .expect("the selection should save");

    assert_eq!(updated.current_conversation(), None);
    assert_eq!(
        store
            .get(session.id())
            .expect("the session should be readable")
            .expect("the session should exist")
            .current_conversation(),
        None,
        "save must persist the cleared selection"
    );
}

#[test]
fn edit_without_a_change_keeps_the_current_selection() {
    let store = temporary_store();
    let session = get_or_create(
        &store,
        &SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10)),
    )
    .expect("the session should resolve");
    store
        .edit(session.id())
        .current_conversation(conversation_id())
        .save()
        .expect("the selection should save");

    let unchanged = store
        .edit(session.id())
        .save()
        .expect("an unchanged session should save");

    assert_eq!(unchanged.current_conversation(), Some(conversation_id()));
}

#[test]
fn editing_a_missing_session_fails_at_save() {
    let store = temporary_store();

    let error = store
        .edit(SessionId::new())
        .current_conversation(conversation_id())
        .save()
        .expect_err("editing a missing session must fail");

    assert!(
        matches!(error, SessionStoreError::SessionNotFound(_)),
        "the failure must identify the missing session"
    );
}

#[test]
fn saving_a_session_never_modifies_bindings() {
    let store = temporary_store();
    let key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let bound = get_or_create(&store, &key).expect("the session should resolve");

    let unbound = store.create().save().expect("the session should save");
    assert_ne!(unbound.id(), bound.id());
    store
        .edit(unbound.id())
        .current_conversation(conversation_id())
        .save()
        .expect("the selection should save");

    assert_eq!(
        store
            .find(&key)
            .expect("the lookup should succeed")
            .map(|session| session.id()),
        Some(bound.id()),
        "saving a session must not change which session its key binds to"
    );
}

#[test]
fn adopt_binds_a_key_to_an_existing_session() {
    let store = temporary_store();
    let original_key = SessionKey::UnixSession(unix_key(1000, BOOT_ID, 10));
    let original = get_or_create(&store, &original_key).expect("the session should resolve");

    let new_terminal_key = SessionKey::UnixSession(unix_key(9000, BOOT_ID, 10));
    let fresh = get_or_create(&store, &new_terminal_key).expect("the new terminal should resolve");
    assert_ne!(fresh.id(), original.id());

    store
        .adopt(&new_terminal_key, original.id())
        .expect("the adoption should succeed");

    let continued =
        get_or_create(&store, &new_terminal_key).expect("the adopted session should resolve");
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

    let error = store.find(&key).expect_err("corrupt data must fail");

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

    let error = store.find(&key).expect_err("an invalid key must fail");

    assert!(matches!(error, SessionStoreError::CorruptData));
}

#[test]
fn create_applies_a_later_change_to_the_same_builder() {
    let store = temporary_store();
    let other_conversation = ConversationId::from_str("cnv_1122dd448899aabbccdd112233445566")
        .expect("the conversation id should parse");

    let session = store
        .create()
        .current_conversation(conversation_id())
        .clear_current_conversation()
        .current_conversation(other_conversation)
        .clear_current_conversation()
        .save()
        .expect("the session should save");

    assert_eq!(session.current_conversation(), None);
}
