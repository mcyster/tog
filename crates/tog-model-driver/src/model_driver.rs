mod error;
mod model_input_event;
mod output;
#[cfg(test)]
mod tests;
mod turn_input;

pub use model_input_event::ModelInputEvent;
pub use output::{ModelDriverOutput, ModelDriverOutputBatch};
pub use turn_input::TurnInput;

use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;

use tog_conversation::{ConversationEventId, ModelSource};

pub type ModelOutputStream = BoxStream<'static, Result<ModelDriverOutputBatch, ModelDriverError>>;

pub trait ModelDriver {
    fn source(&self) -> &ModelSource;

    fn invoke<'invoke>(
        &'invoke self,
        input: TurnInput<'invoke>,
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
