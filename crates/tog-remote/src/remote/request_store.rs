#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::Mutex;

use time::OffsetDateTime;
use uuid::Uuid;

use super::{StoredEchoRequest, format_rfc3339};

const MAXIMUM_STORED_REQUESTS: usize = 1024;

pub(super) struct RequestStore {
    requests: Mutex<VecDeque<StoredEchoRequest>>,
}

impl RequestStore {
    pub(super) fn new() -> Self {
        Self {
            requests: Mutex::new(VecDeque::new()),
        }
    }

    pub(super) fn store(&self, message: String, time: OffsetDateTime) -> StoredEchoRequest {
        let request = StoredEchoRequest {
            id: format!("req_{}", Uuid::now_v7().simple()),
            message,
            time: format_rfc3339(time),
        };
        let mut requests = self.requests.lock().expect("the request store should lock");
        requests.push_back(request.clone());
        while requests.len() > MAXIMUM_STORED_REQUESTS {
            requests.pop_front();
        }
        request
    }

    pub(super) fn get(&self, id: &str) -> Option<StoredEchoRequest> {
        let requests = self.requests.lock().expect("the request store should lock");
        requests.iter().find(|request| request.id == id).cloned()
    }
}
