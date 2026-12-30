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
    events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::User(user) => Some(InterpretedEvent::User {
                id: event.id(),
                user: user.clone(),
            }),
            ConversationEventPayload::AssistantResponse(response) => {
                Some(InterpretedEvent::Assistant {
                    id: event.id(),
                    response: response.clone(),
                })
            }
            ConversationEventPayload::ToolRequest(request) => Some(InterpretedEvent::ToolRequest {
                id: event.id(),
                request: request.clone(),
            }),
            ConversationEventPayload::ToolResponse(response) => {
                Some(InterpretedEvent::ToolResponse {
                    id: event.id(),
                    response: response.clone(),
                })
            }
            ConversationEventPayload::ModelSpecificEvent(specific_event) => {
                Some(InterpretedEvent::ModelSpecific {
                    id: event.id(),
                    event: specific_event.clone(),
                })
            }
            ConversationEventPayload::Observation(observation) => {
                Some(InterpretedEvent::Observation(observation.clone()))
            }
            ConversationEventPayload::ObservationRemoved(removal) => Some(
                InterpretedEvent::ObservationRemoved(removal.source().clone()),
            ),
            ConversationEventPayload::TurnStart(_)
            | ConversationEventPayload::TurnEnd(_)
            | ConversationEventPayload::ModelRequest(_)
            | ConversationEventPayload::ModelResponse(_)
            | ConversationEventPayload::Automation(_)
            | ConversationEventPayload::Context(_)
            | ConversationEventPayload::Instructions(_)
            | ConversationEventPayload::Tools(_) => None,
        })
        .collect()
}
