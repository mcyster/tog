use std::collections::HashMap;

use super::Conversation;
use crate::conversation::events::{
    ConversationEvent, ConversationEventId, ConversationEventPayload,
};
use crate::conversation::{Context, Tools};

pub struct ConversationView<'conversation> {
    conversation: &'conversation dyn Conversation,
}

impl<'conversation> ConversationView<'conversation> {
    pub fn new(conversation: &'conversation dyn Conversation) -> Self {
        Self { conversation }
    }

    pub fn events(&self) -> &[ConversationEvent] {
        self.conversation.events()
    }

    pub fn events_through(&self, boundary: ConversationEventId) -> &[ConversationEvent] {
        let events = self.events();
        events
            .iter()
            .position(|event| event.id() == boundary)
            .map(|index| &events[..=index])
            .unwrap_or_else(|| {
                panic!("conversation boundary {boundary} must reference a committed event")
            })
    }

    pub fn tools(&self) -> Option<&Tools> {
        latest_tools(self.events())
    }

    #[allow(dead_code)]
    pub(crate) fn effective_contexts(
        &'conversation self,
    ) -> HashMap<&'conversation str, &'conversation Context> {
        let mut effective = HashMap::new();
        for event in self.events() {
            if let ConversationEventPayload::Context(context) = event.payload() {
                effective.insert(context.name(), context);
            }
        }
        effective
    }
}

pub fn latest_tools(events: &[ConversationEvent]) -> Option<&Tools> {
    events.iter().rev().find_map(|event| match event.payload() {
        ConversationEventPayload::Tools(tools) => Some(tools),
        _ => None,
    })
}
