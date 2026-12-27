use std::collections::HashMap;
use std::error::Error;
use std::fmt::{Display, Formatter};

use super::Conversation;
use crate::conversation::Context;
use crate::conversation::events::{
    ConversationEvent, ConversationEventId, ConversationEventPayload, Instruction,
};
use tog_tool::ToolsetDefinition;

/// A conversation viewed at one point in its history.
///
/// A view owns a bounded event history: either the whole conversation or the
/// events through an inclusive boundary event. Every view method interprets
/// that same history, so the conversation domain owns how its history is read.
pub struct ConversationView<'a> {
    events: &'a [ConversationEvent],
}

impl<'a> ConversationView<'a> {
    /// A view of the whole conversation history.
    pub fn latest(conversation: &'a dyn Conversation) -> Self {
        Self {
            events: conversation.events(),
        }
    }

    /// A view through an inclusive boundary event.
    ///
    /// The boundary must reference a committed event in the conversation;
    /// otherwise the view cannot be constructed.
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

    pub fn events(&self) -> &[ConversationEvent] {
        self.events
    }

    pub fn tools(&self) -> Option<&ToolsetDefinition> {
        latest_tools(self.events)
    }

    pub fn instructions(&self) -> Vec<&Instruction> {
        effective_instructions(self.events)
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

fn effective_instructions(events: &[ConversationEvent]) -> Vec<&Instruction> {
    let mut effective: Vec<&Instruction> = Vec::new();
    for event in events {
        match event.payload() {
            ConversationEventPayload::InstructionSet(instruction) => {
                if let Some(existing) = effective
                    .iter_mut()
                    .find(|existing| existing.id() == instruction.id())
                {
                    *existing = instruction;
                } else {
                    effective.push(instruction);
                }
            }
            ConversationEventPayload::InstructionUnset(unset) => {
                effective.retain(|instruction| instruction.id() != unset.id());
            }
            _ => {}
        }
    }
    effective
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
