use std::path::PathBuf;

use super::FileSessionStore;
use tog_conversation::ConversationId;
use tog_session::{Session, SessionKey, SessionStore};

fn temporary_store() -> FileSessionStore {
    let directory = std::env::temp_dir().join(format!("tog-session-test-{}", uuid::Uuid::now_v7()));
    FileSessionStore::new(directory).expect("the session store should be created")
}

fn session_key(storage_key: &str) -> SessionKey {
    SessionKey::new(storage_key.to_owned()).expect("the session key should be valid")
}

fn persisted_directory() -> PathBuf {
    std::env::temp_dir().join(format!("tog-session-persist-{}", uuid::Uuid::now_v7()))
}

#[test]
fn a_missing_session_returns_none() {
    let store = temporary_store();
    assert_eq!(
        store
            .get(&session_key("key-a"))
            .expect("get should succeed"),
        None
    );
}

#[test]
fn saving_and_getting_a_session_round_trips() {
    let store = temporary_store();
    let session = Session::selecting(ConversationId::new());
    store
        .save(&session_key("key-a"), &session)
        .expect("save should succeed");
    assert_eq!(
        store
            .get(&session_key("key-a"))
            .expect("get should succeed"),
        Some(session)
    );
}

#[test]
fn saving_replaces_an_existing_session() {
    let store = temporary_store();
    let first = Session::selecting(ConversationId::new());
    store
        .save(&session_key("key-a"), &first)
        .expect("the first save should succeed");
    let second = Session::selecting(ConversationId::new());
    store
        .save(&session_key("key-a"), &second)
        .expect("the second save should succeed");
    assert_eq!(
        store
            .get(&session_key("key-a"))
            .expect("get should succeed"),
        Some(second)
    );
}

#[test]
fn distinct_keys_have_independent_sessions() {
    let store = temporary_store();
    let session = Session::selecting(ConversationId::new());
    store
        .save(&session_key("key-a"), &session)
        .expect("save should succeed");
    assert_eq!(
        store
            .get(&session_key("key-b"))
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
        .save(&session_key("key-a"), &session)
        .expect("save should succeed");

    let restored = FileSessionStore::new(directory)
        .expect("the store should be created")
        .get(&session_key("key-a"))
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
    let key = session_key("key-a");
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
