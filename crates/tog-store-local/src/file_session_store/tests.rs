use std::path::PathBuf;

use super::FileSessionStore;
use tog_conversation::ConversationId;
use tog_session::{Session, SessionKey, SessionStore, UnixSessionKey};

#[derive(Clone)]
struct TestSessionKey {
    namespace: String,
    value: String,
}

impl TestSessionKey {
    fn new(namespace: &str, value: &str) -> Self {
        Self {
            namespace: namespace.to_owned(),
            value: value.to_owned(),
        }
    }
}

impl SessionKey for TestSessionKey {
    fn namespace(&self) -> &str {
        &self.namespace
    }

    fn value(&self) -> &str {
        &self.value
    }
}

fn temporary_store() -> FileSessionStore {
    let directory = std::env::temp_dir().join(format!("tog-session-test-{}", uuid::Uuid::now_v7()));
    FileSessionStore::new(directory).expect("the session store should be created")
}

fn persisted_directory() -> PathBuf {
    std::env::temp_dir().join(format!("tog-session-persist-{}", uuid::Uuid::now_v7()))
}

fn unix_key(session_id: u32, boot_id: &str, leader_start_time: u64) -> UnixSessionKey {
    UnixSessionKey::new(session_id, boot_id.to_owned(), leader_start_time)
        .expect("the unix session key should be valid")
}

#[test]
fn a_missing_session_returns_none() {
    let store = temporary_store();
    assert_eq!(
        store
            .get(&TestSessionKey::new("test", "key-a"))
            .expect("get should succeed"),
        None
    );
}

#[test]
fn saving_and_getting_a_session_round_trips() {
    let store = temporary_store();
    let session = Session::selecting(ConversationId::new());
    store
        .save(&TestSessionKey::new("test", "key-a"), &session)
        .expect("save should succeed");
    assert_eq!(
        store
            .get(&TestSessionKey::new("test", "key-a"))
            .expect("get should succeed"),
        Some(session)
    );
}

#[test]
fn saving_replaces_an_existing_session() {
    let store = temporary_store();
    let first = Session::selecting(ConversationId::new());
    store
        .save(&TestSessionKey::new("test", "key-a"), &first)
        .expect("the first save should succeed");
    let second = Session::selecting(ConversationId::new());
    store
        .save(&TestSessionKey::new("test", "key-a"), &second)
        .expect("the second save should succeed");
    assert_eq!(
        store
            .get(&TestSessionKey::new("test", "key-a"))
            .expect("get should succeed"),
        Some(second)
    );
}

#[test]
fn distinct_keys_have_independent_sessions() {
    let store = temporary_store();
    let session = Session::selecting(ConversationId::new());
    store
        .save(&TestSessionKey::new("test", "key-a"), &session)
        .expect("save should succeed");
    assert_eq!(
        store
            .get(&TestSessionKey::new("test", "key-b"))
            .expect("get should succeed"),
        None
    );
}

#[test]
fn a_session_persists_across_store_instances() {
    let directory = persisted_directory();
    let session = Session::selecting(ConversationId::new());
    FileSessionStore::new(directory.clone())
        .expect("the store should be created")
        .save(&TestSessionKey::new("test", "key-a"), &session)
        .expect("save should succeed");

    let restored = FileSessionStore::new(directory)
        .expect("the store should be created")
        .get(&TestSessionKey::new("test", "key-a"))
        .expect("get should succeed");
    assert_eq!(restored, Some(session));
}

#[test]
fn concurrent_saves_from_separate_stores_leave_a_complete_session() {
    let directory = persisted_directory();
    let observing_directory = directory.clone();
    let first_store =
        FileSessionStore::new(directory.clone()).expect("the first store should be created");
    let second_store =
        FileSessionStore::new(directory).expect("the second store should be created");
    let key = TestSessionKey::new("test", "key-a");
    let expected_first = Session::selecting(ConversationId::new());
    let expected_second = Session::selecting(ConversationId::new());
    let first_session = expected_first.clone();
    let second_session = expected_second.clone();

    let first_writer = std::thread::spawn({
        let key = key.clone();
        move || first_store.save(&key, &first_session).is_ok()
    });
    let second_writer = std::thread::spawn({
        let key = key.clone();
        move || second_store.save(&key, &second_session).is_ok()
    });
    first_writer.join().expect("the first writer should finish");
    second_writer
        .join()
        .expect("the second writer should finish");

    let stored = FileSessionStore::new(observing_directory)
        .expect("the observing store should be created")
        .get(&key)
        .expect("get should succeed")
        .expect("a session should be stored");
    assert!(
        stored == expected_first || stored == expected_second,
        "the stored session must be one of the complete written values"
    );
}

#[test]
fn equivalent_unix_session_identities_resolve_to_the_same_session() {
    let store = temporary_store();
    let first_key = unix_key(91011, "boot-id", 8192);
    let equivalent_key = unix_key(91011, "boot-id", 8192);
    let session = Session::selecting(ConversationId::new());
    store
        .save(&first_key, &session)
        .expect("save should succeed");
    assert_eq!(
        store.get(&equivalent_key).expect("get should succeed"),
        Some(session)
    );
}

#[test]
fn recycled_session_identifiers_with_different_verification_resolve_independently() {
    let store = temporary_store();
    let original_key = unix_key(91011, "boot-id", 8192);
    let recycled_key = unix_key(91011, "boot-id", 999999);
    let original_session = Session::selecting(ConversationId::new());
    let recycled_session = Session::selecting(ConversationId::new());
    store
        .save(&original_key, &original_session)
        .expect("the original session should save");
    store
        .save(&recycled_key, &recycled_session)
        .expect("the recycled session should save");
    assert_eq!(
        store.get(&original_key).expect("get should succeed"),
        Some(original_session)
    );
    assert_eq!(
        store.get(&recycled_key).expect("get should succeed"),
        Some(recycled_session)
    );
}

#[test]
fn different_key_namespaces_cannot_collide() {
    let store = temporary_store();
    let unix_key = unix_key(91011, "boot-id", 8192);
    let other_namespace_key = TestSessionKey::new("web", unix_key.value());
    let unix_session = Session::selecting(ConversationId::new());
    let other_session = Session::selecting(ConversationId::new());
    store
        .save(&unix_key, &unix_session)
        .expect("the unix session should save");
    store
        .save(&other_namespace_key, &other_session)
        .expect("the other session should save");
    assert_eq!(
        store.get(&unix_key).expect("get should succeed"),
        Some(unix_session)
    );
    assert_eq!(
        store.get(&other_namespace_key).expect("get should succeed"),
        Some(other_session)
    );
}

#[test]
fn an_unrelated_session_key_implementation_works_without_store_changes() {
    let store = temporary_store();
    let session = Session::selecting(ConversationId::new());
    let key = TestSessionKey::new("test", "unrelated-value");
    store.save(&key, &session).expect("save should succeed");
    assert_eq!(store.get(&key).expect("get should succeed"), Some(session));
}
