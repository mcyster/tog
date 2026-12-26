use serde::{Deserialize, Serialize};

use tog::conversation::ConversationEvent;

const SCHEMA_VERSION: u32 = 18;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ConversationEventRecord {
    pub(super) position: u64,
    schema_version: u32,
    #[serde(flatten)]
    pub(super) event: ConversationEvent,
}

impl ConversationEventRecord {
    pub fn new(position: u64, event: ConversationEvent) -> Self {
        Self {
            position,
            schema_version: SCHEMA_VERSION,
            event,
        }
    }

    pub fn position(&self) -> u64 {
        self.position
    }

    pub fn event(&self) -> &ConversationEvent {
        &self.event
    }
}
