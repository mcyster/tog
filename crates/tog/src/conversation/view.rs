use std::collections::HashMap;
use std::error::Error;
use std::fmt::{Display, Formatter};

use super::Conversation;
use crate::conversation::Context;
use crate::conversation::events::{
    ConversationEvent, ConversationEventId, ConversationEventPayload,
};
use crate::toolset::ToolsetDefinition;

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

    pub fn events_through(
        &self,
        boundary: ConversationEventId,
    ) -> Result<&[ConversationEvent], ConversationViewError> {
        let events = self.events();
        events
            .iter()
            .position(|event| event.id() == boundary)
            .map(|index| &events[..=index])
            .ok_or(ConversationViewError(boundary))
    }

    pub fn tools(&self) -> Option<&ToolsetDefinition> {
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

pub fn latest_tools(events: &[ConversationEvent]) -> Option<&ToolsetDefinition> {
    events.iter().rev().find_map(|event| match event.payload() {
        ConversationEventPayload::Tools(toolset_definition) => Some(toolset_definition),
        _ => None,
    })
}

#[derive(Debug, Eq, PartialEq)]
pub struct ConversationViewError(pub ConversationEventId);

impl Display for ConversationViewError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "conversation boundary {} must reference a committed event",
            self.0
        )
    }
}

impl Error for ConversationViewError {}
