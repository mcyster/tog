use super::{MAXIMUM_STORED_REQUESTS, RequestStore};
use time::OffsetDateTime;

#[test]
fn stores_and_retrieves_a_request_by_identifier() {
    let store = RequestStore::new();
    let stored = store.store("hello".to_owned(), OffsetDateTime::now_utc());
    let retrieved = store
        .get(&stored.id)
        .expect("the stored request should be retrievable");
    assert_eq!(retrieved.message, "hello");
    assert!(store.get("req_missing").is_none());
}

#[test]
fn evicts_the_oldest_request_when_full() {
    let store = RequestStore::new();
    let mut first_id = None;
    for index in 0..MAXIMUM_STORED_REQUESTS + 1 {
        let stored = store.store(format!("message {index}"), OffsetDateTime::now_utc());
        if first_id.is_none() {
            first_id = Some(stored.id);
        }
    }
    let first_id = first_id.expect("at least one request should have been stored");
    assert!(
        store.get(&first_id).is_none(),
        "the oldest request should have been evicted"
    );
}
