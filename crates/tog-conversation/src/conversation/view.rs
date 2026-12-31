use std::collections::HashMap;
use std::error::Error;
use std::fmt::{Display, Formatter};

use super::Conversation;
use crate::conversation::Context;
use crate::conversation::events::{
    ConversationEvent, ConversationEventId, ConversationEventPayload, InstructionSet, Observation,
    ObservationSource,
};
use tog_tool::ToolsetDefinition;

pub struct ConversationView<'a> {
    events: &'a [ConversationEvent],
}

impl<'a> ConversationView<'a> {
    pub fn latest(conversation: &'a dyn Conversation) -> Self {
        Self {
            events: conversation.events(),
        }
    }

    pub fn through(
        conversation: &'a dyn Conversation,
        boundary: ConversationEventId,
    ) -> Result<Self, ConversationViewError> {
        let events = conversation.events();
        let boundary_index = events
            .iter()
            .position(|event| event.id() == boundary)
            .ok_or(ConversationViewError(boundary))?;
        Ok(Self {
            events: &events[..=boundary_index],
        })
    }

    pub fn events(&self) -> &'a [ConversationEvent] {
        self.events
    }

    pub fn tools(&self) -> Option<&ToolsetDefinition> {
        latest_tools(self.events)
    }

    pub fn instructions(&self) -> Option<&InstructionSet> {
        latest_instructions(self.events)
    }

    pub fn observation(&self, source: &ObservationSource) -> Option<&Observation> {
        for event in self.events.iter().rev() {
            match event.payload() {
                ConversationEventPayload::Observation(observation) => {
                    if observation.source() == source {
                        return Some(observation);
                    }
                }
                ConversationEventPayload::ObservationRemoved(removal) => {
                    if removal.source() == source {
                        return None;
                    }
                }
                _ => {}
            }
        }
        None
    }

    #[allow(dead_code)]
    pub(crate) fn effective_contexts(&self) -> HashMap<&str, &Context> {
        let mut effective = HashMap::new();
        for event in self.events {
            if let ConversationEventPayload::Context(context) = event.payload() {
                effective.insert(context.name(), context);
            }
        }
        effective
    }
}

fn latest_tools(events: &[ConversationEvent]) -> Option<&ToolsetDefinition> {
    events.iter().rev().find_map(|event| match event.payload() {
        ConversationEventPayload::Tools(toolset_definition) => Some(toolset_definition),
        _ => None,
    })
}

fn latest_instructions(events: &[ConversationEvent]) -> Option<&InstructionSet> {
    events.iter().rev().find_map(|event| match event.payload() {
        ConversationEventPayload::Instructions(instruction_set) => Some(instruction_set),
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
