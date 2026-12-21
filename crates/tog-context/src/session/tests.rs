use std::str::FromStr;

use serde_json::json;

use super::key::{parse_session_id, parse_start_time};
use super::{
    Session, SessionChange, SessionId, SessionKey, SessionPersister, SessionStore,
    SessionStoreError, UnixSessionKey, get_or_create,
};
use tog::conversation::ConversationId;

const SAMPLE_SESSION_UUID: &str = "0189a404-85ee-7ea6-98f8-8e8e6d2a83c1";

fn valid_session_key() -> UnixSessionKey {
    UnixSessionKey::new(
        12345,
        "36c6d68c-92e5-41bb-a00e-13b81262ce28".to_owned(),
        353009,
    )
    .expect("the session key should be valid")
}

#[test]
fn session_id_uses_the_session_prefix_for_display_storage_and_parsing() {
    let session_id = SessionId::from_str(SAMPLE_SESSION_UUID).expect("the id should parse");
    assert_eq!(
        session_id.to_string(),
        "ses_0189a40485ee7ea698f88e8e6d2a83c1"
    );
    assert_eq!(
        session_id.storage_key(),
        "ses_0189a40485ee7ea698f88e8e6d2a83c1"
    );
    let bare = SessionId::from_str("0189a404-85ee-7ea6-98f8-8e8e6d2a83c1")
        .expect("an unprefixed uuid should parse");
    assert_eq!(bare, session_id);
    assert!(SessionId::from_str("not-an-id").is_err());
}

#[test]
fn session_id_serializes_as_its_display_form() {
    let session_id = SessionId::from_str(SAMPLE_SESSION_UUID).expect("the id should parse");
    let serialized = serde_json::to_string(&session_id).expect("the id should serialize");
    assert_eq!(serialized, "\"ses_0189a40485ee7ea698f88e8e6d2a83c1\"");
    let round_tripped: SessionId =
        serde_json::from_str(&serialized).expect("the id should deserialize");
    assert_eq!(round_tripped, session_id);
}

#[test]
fn unix_session_key_requires_a_boot_identifier() {
    let missing_boot_id = UnixSessionKey::new(12345, String::new(), 353009);
    assert!(
        matches!(
            missing_boot_id,
            Err(super::InvalidUnixSessionKey::EmptyBootId)
        ),
        "an empty boot identifier must be rejected"
    );
    let blank_boot_id = UnixSessionKey::new(12345, "   ".to_owned(), 353009);
    assert!(
        matches!(
            blank_boot_id,
            Err(super::InvalidUnixSessionKey::EmptyBootId)
        ),
        "a blank boot identifier must be rejected"
    );
}

#[test]
fn session_keys_compare_by_session_identity_and_verification() {
    let key = SessionKey::UnixSession(valid_session_key());
    let same_key = SessionKey::UnixSession(valid_session_key());
    let recycled = SessionKey::UnixSession(
        UnixSessionKey::new(12345, "other-boot".to_owned(), 353009)
            .expect("the recycled key should be valid"),
    );
    let different_session = SessionKey::UnixSession(
        UnixSessionKey::new(
            54321,
            "36c6d68c-92e5-41bb-a00e-13b81262ce28".to_owned(),
            353009,
        )
        .expect("the other key should be valid"),
    );
    assert_eq!(key, same_key);
    assert_ne!(
        key, recycled,
        "a recycled session id must not reuse the binding"
    );
    assert_ne!(key, different_session);
}

#[test]
fn session_key_storage_key_uses_the_stable_unix_session_identity() {
    let key = SessionKey::UnixSession(valid_session_key());
    assert_eq!(key.storage_key(), "unix-session:12345");
    assert_eq!(key.to_string(), "unix-session:12345");
}

#[test]
fn session_key_serializes_with_its_key_type() {
    let key = SessionKey::UnixSession(valid_session_key());
    let serialized = serde_json::to_value(&key).expect("the key should serialize");
    assert_eq!(
        serialized,
        json!({
            "unix_session": {
                "session_id": 12345,
                "boot_id": "36c6d68c-92e5-41bb-a00e-13b81262ce28",
                "leader_start_time": 353009
            }
        })
    );
    let round_tripped: SessionKey =
        serde_json::from_value(serialized).expect("the key should deserialize");
    assert_eq!(round_tripped, key);
}

#[test]
fn session_exposes_its_identifier_and_optional_selection() {
    let session_id = SessionId::from_str(SAMPLE_SESSION_UUID).expect("the id should parse");
    let fresh = Session::new(session_id, None);
    assert_eq!(fresh.id(), session_id);
    assert_eq!(fresh.current_conversation(), None);
    let conversation_id = ConversationId::from_str(&format!("cnv_{SAMPLE_SESSION_UUID}"))
        .expect("the conversation id should parse");
    let selected = Session::new(session_id, Some(conversation_id));
    assert_eq!(selected.current_conversation(), Some(conversation_id));
}

#[test]
fn session_serializes_its_selection() {
    let session_id = SessionId::from_str(SAMPLE_SESSION_UUID).expect("the id should parse");
    let conversation_id = ConversationId::from_str(&format!("cnv_{SAMPLE_SESSION_UUID}"))
        .expect("the conversation id should parse");
    let session = Session::new(session_id, Some(conversation_id));
    let serialized = serde_json::to_value(&session).expect("the session should serialize");
    assert_eq!(
        serialized,
        json!({
            "id": "ses_0189a40485ee7ea698f88e8e6d2a83c1",
            "current_conversation": "cnv_0189a40485ee7ea698f88e8e6d2a83c1"
        })
    );
    let round_tripped: Session =
        serde_json::from_value(serialized).expect("the session should deserialize");
    assert_eq!(round_tripped, session);
}

#[test]
fn proc_stat_parsing_reads_the_session_identifier_and_start_time() {
    let stat = concat!(
        "10572 (tog) R 10568 10568 10568 0 -1 4194304 ",
        "306 0 0 0 0 0 0 0 20 0 1 0 353009 17358848 1179 "
    );
    assert_eq!(
        parse_session_id(stat).expect("the session identifier should parse"),
        10568
    );
    assert_eq!(
        parse_start_time(stat).expect("the start time should parse"),
        353009
    );
}

#[test]
fn proc_stat_parsing_handles_process_names_with_spaces_and_parentheses() {
    let stat = concat!(
        "42 (my shell) with parens) S 1 42 42 0 -1 4194304 ",
        "306 0 0 0 0 0 0 0 20 0 1 0 353009 17358848 1179 "
    );
    assert_eq!(
        parse_session_id(stat).expect("the session identifier should parse"),
        42
    );
    assert_eq!(
        parse_start_time(stat).expect("the start time should parse"),
        353009
    );
}

#[test]
fn proc_stat_parsing_rejects_short_or_malformed_input() {
    assert!(parse_session_id("12 (x) R").is_err());
    assert!(parse_start_time("12 (x) R 1 2 3").is_err());
    assert!(parse_session_id("no parentheses here").is_err());
    assert!(parse_session_id("").is_err());
}

struct MemorySessionStore {
    sessions: std::sync::RwLock<std::collections::HashMap<SessionId, Session>>,
    bindings: std::sync::RwLock<std::collections::HashMap<SessionKey, SessionId>>,
}

impl MemorySessionStore {
    fn new() -> Self {
        Self {
            sessions: Default::default(),
            bindings: Default::default(),
        }
    }

    fn session_count(&self) -> usize {
        self.sessions
            .read()
            .expect("the sessions lock should work")
            .len()
    }
}

fn applied_conversation(
    change: Option<SessionChange>,
    current: Option<ConversationId>,
) -> Option<ConversationId> {
    match change {
        None => current,
        Some(SessionChange::CurrentConversation(conversation_id)) => Some(conversation_id),
        Some(SessionChange::ClearCurrentConversation) => None,
    }
}

impl SessionPersister for MemorySessionStore {
    fn persist_creation(
        &self,
        change: Option<SessionChange>,
    ) -> Result<Session, SessionStoreError> {
        let session = Session::new(SessionId::new(), applied_conversation(change, None));
        self.sessions
            .write()
            .expect("the sessions lock should work")
            .insert(session.id(), session.clone());
        Ok(session)
    }

    fn persist_modification(
        &self,
        session_id: SessionId,
        change: Option<SessionChange>,
    ) -> Result<Session, SessionStoreError> {
        let current = self
            .sessions
            .read()
            .expect("the sessions lock should work")
            .get(&session_id)
            .cloned()
            .ok_or(SessionStoreError::SessionNotFound(session_id))?;
        let updated = Session::new(
            session_id,
            applied_conversation(change, current.current_conversation()),
        );
        self.sessions
            .write()
            .expect("the sessions lock should work")
            .insert(session_id, updated.clone());
        Ok(updated)
    }
}

impl SessionStore for MemorySessionStore {
    fn get(&self, session_id: SessionId) -> Result<Option<Session>, SessionStoreError> {
        Ok(self
            .sessions
            .read()
            .expect("the sessions lock should work")
            .get(&session_id)
            .cloned())
    }

    fn find(&self, key: &SessionKey) -> Result<Option<Session>, SessionStoreError> {
        let Some(session_id) = self
            .bindings
            .read()
            .expect("the bindings lock should work")
            .get(key)
            .copied()
        else {
            return Ok(None);
        };
        self.get(session_id)
    }

    fn adopt(&self, key: &SessionKey, session_id: SessionId) -> Result<(), SessionStoreError> {
        if self.get(session_id)?.is_none() {
            return Err(SessionStoreError::SessionNotFound(session_id));
        }
        self.bindings
            .write()
            .expect("the bindings lock should work")
            .insert(key.clone(), session_id);
        Ok(())
    }
}

fn conversation_id() -> ConversationId {
    ConversationId::from_str("cnv_0189a40485ee7ea698f88e8e6d2a83c1")
        .expect("the conversation id should parse")
}

#[test]
fn builder_defers_persistence_until_save() {
    let store = MemorySessionStore::new();

    let _builder = store.create().current_conversation(conversation_id());

    assert_eq!(store.session_count(), 0, "building alone must not persist");
}

#[test]
fn create_saves_a_session_with_the_requested_selection() {
    let store = MemorySessionStore::new();

    let session = store
        .create()
        .current_conversation(conversation_id())
        .save()
        .expect("the session should save");

    assert_eq!(session.current_conversation(), Some(conversation_id()));
    assert_eq!(
        store.get(session.id()).expect("the lookup should succeed"),
        Some(session.clone())
    );
}

#[test]
fn create_with_clear_saves_a_session_without_a_selection() {
    let store = MemorySessionStore::new();

    let session = store
        .create()
        .clear_current_conversation()
        .save()
        .expect("the session should save");

    assert_eq!(session.current_conversation(), None);
}

#[test]
fn edit_applies_set_clear_and_unchanged_changes() {
    let store = MemorySessionStore::new();
    let session = get_or_create(&store, &SessionKey::UnixSession(valid_session_key()))
        .expect("the session should resolve");

    let set = store
        .edit(session.id())
        .current_conversation(conversation_id())
        .save()
        .expect("the selection should save");
    assert_eq!(set.current_conversation(), Some(conversation_id()));

    let unchanged = store
        .edit(session.id())
        .save()
        .expect("the unchanged session should save");
    assert_eq!(unchanged.current_conversation(), Some(conversation_id()));

    let cleared = store
        .edit(session.id())
        .clear_current_conversation()
        .save()
        .expect("the selection should save");
    assert_eq!(cleared.current_conversation(), None);
}

#[test]
fn editing_a_missing_session_fails_at_save() {
    let store = MemorySessionStore::new();

    let error = store
        .edit(SessionId::new())
        .current_conversation(conversation_id())
        .save()
        .expect_err("editing a missing session must fail");

    assert!(matches!(error, SessionStoreError::SessionNotFound(_)));
}

#[test]
fn the_last_change_wins_on_a_builder() {
    let store = MemorySessionStore::new();

    let session = store
        .create()
        .current_conversation(conversation_id())
        .clear_current_conversation()
        .save()
        .expect("the session should save");

    assert_eq!(session.current_conversation(), None);
}

#[test]
fn get_or_create_creates_reuses_and_binds() {
    let store = MemorySessionStore::new();
    let key = SessionKey::UnixSession(valid_session_key());

    let first = get_or_create(&store, &key).expect("the session should resolve");
    let second = get_or_create(&store, &SessionKey::UnixSession(valid_session_key()))
        .expect("the session should resolve again");
    assert_eq!(second.id(), first.id());

    let other_key = SessionKey::UnixSession(
        UnixSessionKey::new(9999, "other-boot".to_owned(), 5).expect("the key should be valid"),
    );
    let third = get_or_create(&store, &other_key).expect("the other session should resolve");
    assert_ne!(third.id(), first.id());
    assert_eq!(
        store.find(&key).expect("the lookup should succeed"),
        Some(first),
        "get_or_create must leave the first key bound to its session"
    );
}

#[test]
fn saving_a_builder_does_not_change_bindings() {
    let store = MemorySessionStore::new();
    let key = SessionKey::UnixSession(valid_session_key());
    let bound = get_or_create(&store, &key).expect("the session should resolve");

    store
        .create()
        .current_conversation(conversation_id())
        .save()
        .expect("the unbound session should save");

    assert_eq!(
        store.find(&key).expect("the lookup should succeed"),
        Some(bound),
        "saving another session must not rebind an existing key"
    );
}
