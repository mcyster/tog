use std::error::Error;
use std::fmt::{Display, Formatter};

use tog_conversation::{
    Conversation, ConversationEventId, ConversationEventPayload, ConversationView, InstructionSet,
};
use tog_tool::ToolsetDefinition;

use super::ModelInputEvent;

pub struct ModelRequestInput<'a> {
    conversation: ConversationView<'a>,
    model_request_id: ConversationEventId,
}

impl<'a> ModelRequestInput<'a> {
    pub fn new(
        conversation: &'a dyn Conversation,
        model_request_id: ConversationEventId,
    ) -> Result<Self, ModelRequestInputError> {
        let input_through = match conversation
            .events()
            .iter()
            .find(|event| event.id() == model_request_id)
            .ok_or(ModelRequestInputError::Missing { model_request_id })?
            .payload()
        {
            ConversationEventPayload::ModelRequest(request) => request.input_through(),
            _ => return Err(ModelRequestInputError::NotAModelRequest { model_request_id }),
        };
        Ok(Self {
            conversation: ConversationView::through(conversation, input_through)
                .expect("the recorded model request input boundary is a committed event"),
            model_request_id,
        })
    }

    pub fn events(&self) -> impl Iterator<Item = ModelInputEvent<'a>> + 'a {
        self.conversation
            .events()
            .iter()
            .filter_map(ModelInputEvent::from_event)
    }

    pub fn tools(&self) -> Option<&ToolsetDefinition> {
        self.conversation.tools()
    }

    pub fn instructions(&self) -> Option<&InstructionSet> {
        self.conversation.instructions()
    }

    pub fn model_request_id(&self) -> ConversationEventId {
        self.model_request_id
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum ModelRequestInputError {
    Missing {
        model_request_id: ConversationEventId,
    },
    NotAModelRequest {
        model_request_id: ConversationEventId,
    },
}

impl Display for ModelRequestInputError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing { model_request_id } => write!(
                formatter,
                "model request {model_request_id} is not a committed conversation event"
            ),
            Self::NotAModelRequest { model_request_id } => write!(
                formatter,
                "conversation event {model_request_id} is not a model request"
            ),
        }
    }
}

impl Error for ModelRequestInputError {}
