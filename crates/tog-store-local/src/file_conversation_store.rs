use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

mod lock;
mod log;
mod record;

#[cfg(test)]
mod tests;

use tog::conversation::{
    ConversationEvent, ConversationEventId, ConversationHistory, ConversationId,
};
use tog::conversation_store::{ConversationStore, ConversationStoreError, InvalidAppend};

use crate::private_directory;

const CONVERSATIONS_DIRECTORY_NAME: &str = "conversations";
const LOCK_FILE_NAME: &str = "conversation.lock";

pub use record::ConversationEventRecord;

pub struct FileConversationStore {
    root_directory: PathBuf,
}

impl FileConversationStore {
    pub fn new(root_directory: PathBuf) -> io::Result<Self> {
        private_directory::create(&root_directory)?;
        private_directory::create(&root_directory.join(CONVERSATIONS_DIRECTORY_NAME))?;
        Ok(Self { root_directory })
    }

    pub fn read_log(
        &self,
        conversation_id: ConversationId,
    ) -> Result<Vec<ConversationEventRecord>, ConversationStoreError> {
        let conversation_directory = self.conversation_directory(conversation_id);
        let Some(log) = log::read(&conversation_directory)? else {
            return Err(ConversationStoreError::NotFound(conversation_id));
        };
        ensure_records_belong_to(conversation_id, &log.events)?;
        Ok(log.events)
    }

    fn conversation_directory(&self, conversation_id: ConversationId) -> PathBuf {
        self.root_directory
            .join(CONVERSATIONS_DIRECTORY_NAME)
            .join(conversation_id.storage_key())
    }
}

impl ConversationStore for FileConversationStore {
    fn get(
        &self,
        conversation_id: ConversationId,
    ) -> Result<Box<dyn tog::conversation::Conversation>, ConversationStoreError> {
        let records = self.read_log(conversation_id)?;
        let events = records.into_iter().map(|record| record.event).collect();
        let conversation = ConversationHistory::from_events(events)
            .map_err(ConversationStoreError::InvalidConversation)?;
        Ok(Box::new(conversation))
    }

    fn append(
        &self,
        conversation_id: ConversationId,
        after: Option<ConversationEventId>,
        events: Vec<ConversationEvent>,
    ) -> Result<(), ConversationStoreError> {
        if events.is_empty() {
            return Err(ConversationStoreError::InvalidAppend(
                InvalidAppend::EmptyBatch,
            ));
        }
        ensure_events_belong_to(conversation_id, &events)?;
        let conversation_directory = self.conversation_directory(conversation_id);
        private_directory::create(&conversation_directory)?;
        let _lock = lock::exclusive(&conversation_directory)?;
        let existing_log = log::read(&conversation_directory)?;
        let existing_events = existing_log
            .as_ref()
            .map(|log| log.events.as_slice())
            .unwrap_or_default();
        let current_head = existing_events.last().map(|record| record.event.id());
        if after != current_head {
            return Err(ConversationStoreError::Conflict {
                expected: after,
                current: current_head,
            });
        }
        ensure_unique_event_ids(existing_events, &events)?;
        let previous_position = validate_existing_events(conversation_id, existing_events)?;
        let batch = build_event_batch(previous_position, events)?;
        commit_batch(&conversation_directory, existing_log, &batch)?;
        Ok(())
    }
}

fn commit_batch(
    conversation_directory: &Path,
    existing_log: Option<log::ConversationLog>,
    batch: &[ConversationEventRecord],
) -> io::Result<()> {
    let batch_bytes = log::encode_batch(batch)?;
    match existing_log {
        Some(log) => log::append(conversation_directory, log.committed_length, &batch_bytes),
        None => log::create(conversation_directory, &batch_bytes),
    }
}

fn validate_existing_events(
    conversation_id: ConversationId,
    existing_events: &[ConversationEventRecord],
) -> Result<Option<u64>, ConversationStoreError> {
    if existing_events.is_empty() {
        return Ok(None);
    }
    ensure_records_belong_to(conversation_id, existing_events)?;
    log::ensure_contiguous_positions(existing_events)?;
    Ok(existing_events.last().map(|event| event.position))
}

fn ensure_records_belong_to(
    conversation_id: ConversationId,
    events: &[ConversationEventRecord],
) -> Result<(), ConversationStoreError> {
    for event in events {
        if event.event.conversation_id() != conversation_id {
            return Err(ConversationStoreError::CorruptData);
        }
    }
    Ok(())
}

fn ensure_events_belong_to(
    conversation_id: ConversationId,
    events: &[ConversationEvent],
) -> Result<(), ConversationStoreError> {
    for event in events {
        if event.conversation_id() != conversation_id {
            return Err(ConversationStoreError::InvalidAppend(
                InvalidAppend::WrongConversation {
                    expected: conversation_id,
                    found: event.conversation_id(),
                },
            ));
        }
    }
    Ok(())
}

fn ensure_unique_event_ids(
    existing_events: &[ConversationEventRecord],
    new_events: &[ConversationEvent],
) -> Result<(), ConversationStoreError> {
    let mut seen = existing_events
        .iter()
        .map(|record| record.event.id())
        .collect::<HashSet<_>>();
    for event in new_events {
        if !seen.insert(event.id()) {
            return Err(ConversationStoreError::InvalidAppend(
                InvalidAppend::DuplicateEventId {
                    event_id: event.id(),
                },
            ));
        }
    }
    Ok(())
}

fn build_event_batch(
    previous_position: Option<u64>,
    events: Vec<ConversationEvent>,
) -> io::Result<Vec<ConversationEventRecord>> {
    let first_position = next_position(previous_position)?;
    events
        .into_iter()
        .enumerate()
        .map(|(offset, event)| {
            let position = first_position
                .checked_add(u64::try_from(offset).map_err(io::Error::other)?)
                .ok_or_else(|| io::Error::other("event position overflow"))?;
            Ok(ConversationEventRecord::new(position, event))
        })
        .collect()
}

fn next_position(previous_position: Option<u64>) -> io::Result<u64> {
    match previous_position {
        Some(position) => position
            .checked_add(1)
            .ok_or_else(|| io::Error::other("event position overflow")),
        None => Ok(0),
    }
}
