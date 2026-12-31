use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt::{Display, Formatter};

use crate::conversation::events::{
    ConversationEventId, ConversationEventPayload, ModelEvent, TurnEnd,
};
use crate::conversation::{Conversation, ConversationEvent, ConversationId};

#[derive(Clone, Debug, PartialEq)]
pub struct ConversationHistory {
    id: ConversationId,
    events: Vec<ConversationEvent>,
}

impl ConversationHistory {
    pub fn from_events(events: Vec<ConversationEvent>) -> Result<Self, InvalidConversation> {
        let conversation_id = events
            .first()
            .map(ConversationEvent::conversation_id)
            .ok_or(InvalidConversation::Empty)?;

        let mut seen_ids = HashSet::new();
        for event in &events {
            if !seen_ids.insert(event.id()) {
                return Err(InvalidConversation::DuplicateEventId {
                    event_id: event.id(),
                });
            }
            if event.conversation_id() != conversation_id {
                return Err(InvalidConversation::MixedConversationIds {
                    expected: conversation_id,
                    found: event.conversation_id(),
                });
            }
            event
                .ensure_valid()
                .map_err(|reason| InvalidConversation::InvalidEvent {
                    event_id: event.id(),
                    reason: reason.to_string(),
                })?;
        }

        validate_references(&events)?;

        Ok(Self {
            id: conversation_id,
            events,
        })
    }

    pub fn events(&self) -> &[ConversationEvent] {
        &self.events
    }
}

impl Conversation for ConversationHistory {
    fn id(&self) -> ConversationId {
        self.id
    }

    fn events(&self) -> &[ConversationEvent] {
        &self.events
    }
}

fn validate_references(events: &[ConversationEvent]) -> Result<(), InvalidConversation> {
    let by_id = events
        .iter()
        .map(|event| (event.id(), event))
        .collect::<HashMap<_, _>>();
    let index_of = events
        .iter()
        .enumerate()
        .map(|(index, event)| (event.id(), index))
        .collect::<HashMap<_, _>>();

    let mut closed_turns = HashSet::new();
    let mut resolved_model_responses = HashSet::new();
    let mut claimed_outputs = HashSet::new();

    for event in events {
        match event.payload() {
            ConversationEventPayload::TurnStart(turn_start) => {
                validate_input_through(event, turn_start.input_through(), &by_id)?;
                if let Some(user_id) = turn_start.user_id() {
                    require_kind(&by_id, event, "turn start", user_id, |candidate| {
                        matches!(candidate, ConversationEventPayload::User(_))
                    })?;
                }
            }
            ConversationEventPayload::TurnEnd(turn_end) => {
                validate_turn_end(event, turn_end, &by_id, &mut closed_turns)?;
            }
            ConversationEventPayload::ModelRequest(request) => {
                validate_input_through(event, request.input_through(), &by_id)?;
                require_kind(
                    &by_id,
                    event,
                    "model request",
                    request.turn_id(),
                    |candidate| matches!(candidate, ConversationEventPayload::TurnStart(_)),
                )?;
                for dependency in request.depends_on() {
                    require_kind(
                        &by_id,
                        event,
                        "model request dependency",
                        *dependency,
                        |candidate| matches!(candidate, ConversationEventPayload::ToolRequest(_)),
                    )?;
                }
                if let Some(retry_of) = request.retry_of() {
                    let retried = require_kind(
                        &by_id,
                        event,
                        "model request retry",
                        retry_of,
                        |candidate| matches!(candidate, ConversationEventPayload::ModelRequest(_)),
                    )?;
                    let ConversationEventPayload::ModelRequest(retried_request) = retried.payload()
                    else {
                        unreachable!("the referenced event kind was just checked");
                    };
                    if retried_request.turn_id() != request.turn_id() {
                        return Err(InvalidConversation::InvalidReference {
                            event_id: event.id(),
                            reason: "model request retries a request from a different turn"
                                .to_owned(),
                        });
                    }
                }
            }
            ConversationEventPayload::AssistantResponse(response) => {
                validate_model_request_reference(&by_id, event, response)?;
            }
            ConversationEventPayload::ToolRequest(request) => {
                validate_model_request_reference(&by_id, event, request)?;
            }
            ConversationEventPayload::ModelSpecificEvent(model_specific_event) => {
                validate_model_request_reference(&by_id, event, model_specific_event)?;
            }
            ConversationEventPayload::ToolResponse(response) => {
                require_kind(
                    &by_id,
                    event,
                    "tool response",
                    response.tool_request_id(),
                    |candidate| matches!(candidate, ConversationEventPayload::ToolRequest(_)),
                )?;
            }
            ConversationEventPayload::ModelResponse(response) => {
                validate_model_request_reference(&by_id, event, response)?;
                let response_model_request_id = response.model_request_id();
                if !resolved_model_responses.insert(response_model_request_id) {
                    return Err(InvalidConversation::InvalidReference {
                        event_id: event.id(),
                        reason: "model request has more than one terminal model response"
                            .to_owned(),
                    });
                }
                for output_event_id in response.output_event_ids() {
                    validate_model_response_output(
                        &by_id,
                        &index_of,
                        event,
                        response_model_request_id,
                        *output_event_id,
                        &mut claimed_outputs,
                    )?;
                }
            }
            ConversationEventPayload::User(_)
            | ConversationEventPayload::Automation(_)
            | ConversationEventPayload::Context(_)
            | ConversationEventPayload::Instructions(_)
            | ConversationEventPayload::Observation(_)
            | ConversationEventPayload::ObservationRemoved(_)
            | ConversationEventPayload::Tools(_) => {}
        }
    }
    Ok(())
}

type ReferenceTable<'events> = HashMap<ConversationEventId, &'events ConversationEvent>;

fn validate_input_through(
    event: &ConversationEvent,
    input_through: ConversationEventId,
    by_id: &ReferenceTable<'_>,
) -> Result<(), InvalidConversation> {
    if !by_id.contains_key(&input_through) {
        return Err(InvalidConversation::InvalidReference {
            event_id: event.id(),
            reason: format!(
                "input boundary {input_through} is not a committed event in this conversation"
            ),
        });
    }
    Ok(())
}

fn validate_turn_end(
    event: &ConversationEvent,
    turn_end: &TurnEnd,
    by_id: &ReferenceTable<'_>,
    closed_turns: &mut HashSet<ConversationEventId>,
) -> Result<(), InvalidConversation> {
    require_kind(by_id, event, "turn end", turn_end.turn_id(), |candidate| {
        matches!(candidate, ConversationEventPayload::TurnStart(_))
    })?;
    if !closed_turns.insert(turn_end.turn_id()) {
        return Err(InvalidConversation::InvalidReference {
            event_id: event.id(),
            reason: "turn has more than one terminal turn end event".to_owned(),
        });
    }
    Ok(())
}

fn validate_model_request_reference(
    by_id: &ReferenceTable<'_>,
    event: &ConversationEvent,
    model_event: &dyn ModelEvent,
) -> Result<(), InvalidConversation> {
    require_kind(
        by_id,
        event,
        "model event",
        model_event.model_request_id(),
        |candidate| matches!(candidate, ConversationEventPayload::ModelRequest(_)),
    )?;
    Ok(())
}

fn validate_model_response_output(
    by_id: &ReferenceTable<'_>,
    index_of: &HashMap<ConversationEventId, usize>,
    event: &ConversationEvent,
    response_model_request_id: ConversationEventId,
    output_event_id: ConversationEventId,
    claimed_outputs: &mut HashSet<ConversationEventId>,
) -> Result<(), InvalidConversation> {
    let output =
        by_id
            .get(&output_event_id)
            .ok_or_else(|| InvalidConversation::InvalidReference {
                event_id: event.id(),
                reason: format!(
                    "model response references missing output conversation event {output_event_id}"
                ),
            })?;
    let output_model_request_id = match output.payload() {
        ConversationEventPayload::AssistantResponse(response) => Some(response.model_request_id()),
        ConversationEventPayload::ToolRequest(request) => Some(request.model_request_id()),
        _ => None,
    };
    let Some(output_model_request_id) = output_model_request_id else {
        return Err(InvalidConversation::InvalidReference {
            event_id: event.id(),
            reason: format!("model response output {output_event_id} is not a model output event"),
        });
    };
    if output_model_request_id != response_model_request_id {
        return Err(InvalidConversation::InvalidReference {
            event_id: event.id(),
            reason: format!(
                "model response output {output_event_id} belongs to another model request"
            ),
        });
    }
    let output_index = index_of[&output_event_id];
    let response_index = index_of[&event.id()];
    if output_index >= response_index {
        return Err(InvalidConversation::InvalidReference {
            event_id: event.id(),
            reason: format!(
                "model response output {output_event_id} was recorded after its terminal response"
            ),
        });
    }
    if !claimed_outputs.insert(output_event_id) {
        return Err(InvalidConversation::InvalidReference {
            event_id: event.id(),
            reason: format!(
                "model output {output_event_id} is claimed by more than one model response"
            ),
        });
    }
    Ok(())
}

fn require_kind<'events>(
    by_id: &ReferenceTable<'events>,
    event: &ConversationEvent,
    description: &str,
    referenced_id: ConversationEventId,
    is_expected_kind: impl Fn(&ConversationEventPayload) -> bool,
) -> Result<&'events ConversationEvent, InvalidConversation> {
    let candidate =
        by_id
            .get(&referenced_id)
            .ok_or_else(|| InvalidConversation::InvalidReference {
                event_id: event.id(),
                reason: format!(
                    "{description} references missing conversation event {referenced_id}"
                ),
            })?;
    if !is_expected_kind(candidate.payload()) {
        return Err(InvalidConversation::InvalidReference {
            event_id: event.id(),
            reason: format!("{description} references unexpected event {referenced_id}"),
        });
    }
    Ok(candidate)
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidConversation {
    Empty,
    MixedConversationIds {
        expected: ConversationId,
        found: ConversationId,
    },
    DuplicateEventId {
        event_id: ConversationEventId,
    },
    InvalidEvent {
        event_id: ConversationEventId,
        reason: String,
    },
    InvalidReference {
        event_id: ConversationEventId,
        reason: String,
    },
}

impl Display for InvalidConversation {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(formatter, "a conversation must contain at least one event"),
            Self::MixedConversationIds { expected, found } => write!(
                formatter,
                "conversation event belongs to {found}, expected {expected}"
            ),
            Self::DuplicateEventId { event_id } => {
                write!(
                    formatter,
                    "conversation repeats the event identifier {event_id}"
                )
            }
            Self::InvalidEvent { event_id, reason } => {
                write!(formatter, "invalid conversation event {event_id}: {reason}")
            }
            Self::InvalidReference { event_id, reason } => {
                write!(
                    formatter,
                    "invalid conversation reference at {event_id}: {reason}"
                )
            }
        }
    }
}

impl Error for InvalidConversation {}
