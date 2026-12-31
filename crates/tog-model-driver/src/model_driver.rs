mod error;
mod model_input_event;
mod model_request_input;
mod output;
#[cfg(test)]
mod tests;

pub use model_input_event::ModelInputEvent;
pub use model_request_input::{ModelRequestInput, ModelRequestInputError};
pub use output::{ModelDriverOutput, ModelDriverOutputBatch};

use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;

use tog_conversation::{ConversationEventId, ModelSource};

pub type ModelOutputStream = BoxStream<'static, Result<ModelDriverOutputBatch, ModelDriverError>>;

pub trait ModelDriver {
    fn source(&self) -> &ModelSource;

    fn invoke<'invoke>(
        &'invoke self,
        input: ModelRequestInput<'invoke>,
    ) -> BoxFuture<'invoke, Result<ModelOutputStream, ModelDriverError>>;
}

#[derive(Debug, Eq, PartialEq)]
pub enum ModelDriverError {
    UnexpectedModelRequestReference {
        expected: ConversationEventId,
        found: ConversationEventId,
    },
    TerminalResponseNotAlone {
        model_request_id: ConversationEventId,
    },
    OutputAfterTerminalResponse {
        model_request_id: ConversationEventId,
    },
}

#[derive(Debug, Eq, PartialEq)]
pub struct EmptyModelDriverOutputBatch;
