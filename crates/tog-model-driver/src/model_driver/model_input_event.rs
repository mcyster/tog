use tog_conversation::{
    AssistantResponse, ConversationEvent, ConversationEventId, ConversationEventPayload,
    ModelRequest, ModelResponse, ModelSpecificEvent, Observation, ObservationSource, ToolRequest,
    ToolResponse, User,
};

#[derive(Clone, Debug, PartialEq)]
pub enum ModelInputEvent<'a> {
    User {
        id: ConversationEventId,
        user: &'a User,
    },
    AssistantResponse {
        id: ConversationEventId,
        response: &'a AssistantResponse,
    },
    ModelRequest {
        id: ConversationEventId,
        request: &'a ModelRequest,
    },
    ModelResponse {
        id: ConversationEventId,
        response: &'a ModelResponse,
    },
    ModelSpecificEvent {
        id: ConversationEventId,
        event: &'a ModelSpecificEvent,
    },
    ToolRequest {
        id: ConversationEventId,
        request: &'a ToolRequest,
    },
    ToolResponse {
        id: ConversationEventId,
        response: &'a ToolResponse,
    },
    Observation {
        id: ConversationEventId,
        observation: &'a Observation,
    },
    ObservationRemoved {
        id: ConversationEventId,
        source: &'a ObservationSource,
    },
}

impl<'a> ModelInputEvent<'a> {
    pub(crate) fn from_event(event: &'a ConversationEvent) -> Option<Self> {
        match event.payload() {
            ConversationEventPayload::User(user) => Some(Self::User {
                id: event.id(),
                user,
            }),
            ConversationEventPayload::AssistantResponse(response) => {
                Some(Self::AssistantResponse {
                    id: event.id(),
                    response,
                })
            }
            ConversationEventPayload::ModelRequest(request) => Some(Self::ModelRequest {
                id: event.id(),
                request,
            }),
            ConversationEventPayload::ModelResponse(response) => Some(Self::ModelResponse {
                id: event.id(),
                response,
            }),
            ConversationEventPayload::ModelSpecificEvent(specific_event) => {
                Some(Self::ModelSpecificEvent {
                    id: event.id(),
                    event: specific_event,
                })
            }
            ConversationEventPayload::ToolRequest(request) => Some(Self::ToolRequest {
                id: event.id(),
                request,
            }),
            ConversationEventPayload::ToolResponse(response) => Some(Self::ToolResponse {
                id: event.id(),
                response,
            }),
            ConversationEventPayload::Observation(observation) => Some(Self::Observation {
                id: event.id(),
                observation,
            }),
            ConversationEventPayload::ObservationRemoved(removal) => {
                Some(Self::ObservationRemoved {
                    id: event.id(),
                    source: removal.source(),
                })
            }
            ConversationEventPayload::TurnStart(_)
            | ConversationEventPayload::TurnEnd(_)
            | ConversationEventPayload::Automation(_)
            | ConversationEventPayload::Context(_)
            | ConversationEventPayload::Instructions(_)
            | ConversationEventPayload::Tools(_) => None,
        }
    }
}
