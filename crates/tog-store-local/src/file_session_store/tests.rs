use std::path::PathBuf;

use super::FileSessionStore;
use tog_conversation::ConversationId;
use tog_session::{Session, SessionKey, SessionStore};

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
fn equivalent_session_keys_resolve_to_the_same_session() {
    let store = temporary_store();
    let first_key = TestSessionKey::new("test", "same-value");
    let equivalent_key = TestSessionKey::new("test", "same-value");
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
fn keys_with_distinct_values_resolve_to_independent_sessions() {
    let store = temporary_store();
    let first_key = TestSessionKey::new("test", "value-a");
    let second_key = TestSessionKey::new("test", "value-b");
    let first_session = Session::selecting(ConversationId::new());
    let second_session = Session::selecting(ConversationId::new());
    store
        .save(&first_key, &first_session)
        .expect("the first session should save");
    store
        .save(&second_key, &second_session)
        .expect("the second session should save");
    assert_eq!(
        store.get(&first_key).expect("get should succeed"),
        Some(first_session)
    );
    assert_eq!(
        store.get(&second_key).expect("get should succeed"),
        Some(second_session)
    );
}

#[test]
fn different_key_namespaces_cannot_collide() {
    let store = temporary_store();
    let unix_namespace_key = TestSessionKey::new("unix-session", "shared-value");
    let other_namespace_key = TestSessionKey::new("web", "shared-value");
    let unix_session = Session::selecting(ConversationId::new());
    let other_session = Session::selecting(ConversationId::new());
    store
        .save(&unix_namespace_key, &unix_session)
        .expect("the unix session should save");
    store
        .save(&other_namespace_key, &other_session)
        .expect("the other session should save");
    assert_eq!(
        store.get(&unix_namespace_key).expect("get should succeed"),
        Some(unix_session)
    );
    assert_eq!(
        store.get(&other_namespace_key).expect("get should succeed"),
        Some(other_session)
    );
}

#[test]
fn namespaces_that_collide_when_only_unsafe_namespaces_are_encoded_stay_independent() {
    let store = temporary_store();
    let unsafe_namespace_key = TestSessionKey::new("/", "value");
    let hex_lookalike_key = TestSessionKey::new("2f", "value");
    let unsafe_session = Session::selecting(ConversationId::new());
    let lookalike_session = Session::selecting(ConversationId::new());
    store
        .save(&unsafe_namespace_key, &unsafe_session)
        .expect("the unsafe namespace should save");
    store
        .save(&hex_lookalike_key, &lookalike_session)
        .expect("the lookalike namespace should save");
    assert_eq!(
        store
            .get(&unsafe_namespace_key)
            .expect("get should succeed"),
        Some(unsafe_session)
    );
    assert_eq!(
        store.get(&hex_lookalike_key).expect("get should succeed"),
        Some(lookalike_session)
    );
}

#[test]
fn an_independent_session_key_implementation_works_without_store_changes() {
    let store = temporary_store();
    let session = Session::selecting(ConversationId::new());
    let key = TestSessionKey::new("test", "unrelated-value");
    store.save(&key, &session).expect("save should succeed");
    assert_eq!(store.get(&key).expect("get should succeed"), Some(session));
}
