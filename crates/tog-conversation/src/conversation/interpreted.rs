use crate::conversation::{
    AssistantResponse, ConversationEvent, ConversationEventId, ConversationEventPayload,
    ModelSpecificEvent, Observation, ObservationSource, ToolRequest, ToolResponse, User,
};

#[derive(Clone, Debug, PartialEq)]
pub enum InterpretedEvent {
    User {
        id: ConversationEventId,
        user: User,
    },
    Assistant {
        id: ConversationEventId,
        response: AssistantResponse,
    },
    ToolRequest {
        id: ConversationEventId,
        request: ToolRequest,
    },
    ToolResponse {
        id: ConversationEventId,
        response: ToolResponse,
    },
    ModelSpecific {
        id: ConversationEventId,
        event: ModelSpecificEvent,
    },
    Observation(Observation),
    ObservationRemoved(ObservationSource),
}

pub(super) fn interpreted_history(events: &[ConversationEvent]) -> Vec<InterpretedEvent> {
    let mut interpreted = Vec::new();
    let mut visible: Vec<Observation> = Vec::new();
    let mut effective: Vec<Observation> = Vec::new();
    for event in events {
        match event.payload() {
            ConversationEventPayload::User(user) => {
                interpreted.push(InterpretedEvent::User {
                    id: event.id(),
                    user: user.clone(),
                });
            }
            ConversationEventPayload::AssistantResponse(response) => {
                interpreted.push(InterpretedEvent::Assistant {
                    id: event.id(),
                    response: response.clone(),
                });
            }
            ConversationEventPayload::ToolRequest(request) => {
                interpreted.push(InterpretedEvent::ToolRequest {
                    id: event.id(),
                    request: request.clone(),
                });
            }
            ConversationEventPayload::ToolResponse(response) => {
                interpreted.push(InterpretedEvent::ToolResponse {
                    id: event.id(),
                    response: response.clone(),
                });
            }
            ConversationEventPayload::ModelSpecificEvent(specific_event) => {
                interpreted.push(InterpretedEvent::ModelSpecific {
                    id: event.id(),
                    event: specific_event.clone(),
                });
            }
            ConversationEventPayload::Observation(observation) => {
                set_observation(&mut effective, observation.clone());
            }
            ConversationEventPayload::ObservationRemoved(removal) => {
                effective.retain(|observation| observation.source() != removal.source());
            }
            ConversationEventPayload::TurnStart(_) => {
                flush(&mut interpreted, &mut visible, &mut effective);
            }
            ConversationEventPayload::TurnEnd(_)
            | ConversationEventPayload::ModelRequest(_)
            | ConversationEventPayload::ModelResponse(_)
            | ConversationEventPayload::Automation(_)
            | ConversationEventPayload::Context(_)
            | ConversationEventPayload::Instructions(_)
            | ConversationEventPayload::Tools(_) => {}
        }
    }
    interpreted
}

fn set_observation(effective: &mut Vec<Observation>, observation: Observation) {
    if let Some(existing) = effective
        .iter_mut()
        .find(|existing| existing.source() == observation.source())
    {
        *existing = observation;
    } else {
        effective.push(observation);
    }
}

fn flush(
    interpreted: &mut Vec<InterpretedEvent>,
    visible: &mut Vec<Observation>,
    effective: &mut Vec<Observation>,
) {
    for observation in &*effective {
        match visible
            .iter()
            .find(|visible| visible.source() == observation.source())
        {
            None => interpreted.push(InterpretedEvent::Observation(observation.clone())),
            Some(previous) if previous != observation => {
                interpreted.push(InterpretedEvent::Observation(observation.clone()))
            }
            Some(_) => {}
        }
    }
    for observation in &*visible {
        if !effective
            .iter()
            .any(|current| current.source() == observation.source())
        {
            interpreted.push(InterpretedEvent::ObservationRemoved(
                observation.source().clone(),
            ));
        }
    }
    *visible = effective.clone();
}
