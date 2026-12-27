mod input;
mod stream;
mod usage;

use std::fmt::{Display, Formatter};
use std::str::FromStr;

use futures_util::future::BoxFuture;
use futures_util::{FutureExt, StreamExt};
use reqwest::Client;
use reqwest::StatusCode;
use serde_json::{Map, Value};

use tog_conversation::{Instruction, ModelId, ModelOutcome, ModelSource, ProviderId};
use tog_model_driver::{ModelDriver, ModelDriverError, ModelOutputStream, TurnInput};
use tog_tool::{FailureCategory, OperationFailure};

const PROVIDER_PAYLOAD_VERSION: u32 = 1;
const THOUGHT_EVENT_TYPE: &str = "thought";

#[derive(Debug, Eq, PartialEq)]
pub enum GeminiInteractionsError {
    Authentication(String),
    RateLimited(String),
    Transport(String),
    InvalidRequest(String),
    InvalidResponse(String),
    StreamInterrupted(String),
    Provider(String),
}

impl Display for GeminiInteractionsError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Authentication(message) => write!(formatter, "authentication failed: {message}"),
            Self::RateLimited(message) => write!(formatter, "rate limited: {message}"),
            Self::Transport(message) => write!(formatter, "model transport failed: {message}"),
            Self::InvalidRequest(message) => write!(formatter, "invalid model request: {message}"),
            Self::InvalidResponse(message) => {
                write!(formatter, "invalid model response: {message}")
            }
            Self::StreamInterrupted(message) => write!(
                formatter,
                "model response stream was interrupted: {message}"
            ),
            Self::Provider(message) => write!(formatter, "model provider failed: {message}"),
        }
    }
}

impl std::error::Error for GeminiInteractionsError {}

fn render_instructions(instructions: &[&Instruction]) -> Option<String> {
    if instructions.is_empty() {
        return None;
    }
    let rendered = instructions
        .iter()
        .map(|instruction| {
            if instruction.source().is_empty() {
                instruction.content().to_owned()
            } else {
                format!("[{}]\n{}", instruction.source(), instruction.content())
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    Some(rendered)
}

pub struct GeminiInteractionsModelDriver {
    http_client: Client,
    api_key: String,
    interactions_url: String,
    source: ModelSource,
}

impl GeminiInteractionsModelDriver {
    pub fn from_environment(model: ModelId) -> Result<Self, GeminiInteractionsError> {
        let api_key = std::env::var("GEMINI_API_KEY").map_err(|_| {
            GeminiInteractionsError::Authentication("GEMINI_API_KEY must be set".to_owned())
        })?;
        let base_url = std::env::var("TOG_GEMINI_BASE_URL")
            .unwrap_or_else(|_| "https://generativelanguage.googleapis.com/v1beta".to_owned());
        Ok(Self {
            http_client: Client::new(),
            api_key,
            interactions_url: format!("{}/interactions", base_url.trim_end_matches('/')),
            source: ModelSource::new(
                ProviderId::from_str("gemini")
                    .expect("the Gemini provider identifier should be valid"),
                model,
            ),
        })
    }
}

impl ModelDriver for GeminiInteractionsModelDriver {
    fn source(&self) -> &ModelSource {
        &self.source
    }

    fn invoke<'invoke>(
        &'invoke self,
        input: TurnInput<'invoke>,
    ) -> BoxFuture<'invoke, Result<ModelOutputStream, ModelDriverError>> {
        let model_request_id = input.model_request_id();
        let events = match input.events() {
            Ok(events) => events,
            Err(error) => return futures_util::future::ready(Err(error.into())).boxed(),
        };
        let mut request_body = Map::new();
        request_body.insert(
            "model".to_owned(),
            Value::String(self.source.model().as_str().to_owned()),
        );
        request_body.insert(
            "input".to_owned(),
            input::interactions_input(events, &self.source),
        );
        let instructions = match input.instructions() {
            Ok(instructions) => instructions,
            Err(error) => return futures_util::future::ready(Err(error.into())).boxed(),
        };
        if let Some(rendered_instructions) = render_instructions(&instructions) {
            request_body.insert(
                "system_instruction".to_owned(),
                Value::String(rendered_instructions),
            );
        }
        request_body.insert("stream".to_owned(), Value::Bool(true));
        request_body.insert("store".to_owned(), Value::Bool(false));
        let provider_tools = match input.tools() {
            Ok(toolset_definition) => toolset_definition
                .map(|toolset_definition| {
                    toolset_definition
                        .tools()
                        .iter()
                        .map(input::provider_tool)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            Err(error) => return futures_util::future::ready(Err(error.into())).boxed(),
        };
        if !provider_tools.is_empty() {
            request_body.insert("tools".to_owned(), Value::Array(provider_tools));
        }

        let request = self
            .http_client
            .post(&self.interactions_url)
            .header("x-goog-api-key", &self.api_key)
            .json(&request_body)
            .build();
        let http_client = self.http_client.clone();
        async move {
            let request = match request {
                Ok(request) => request,
                Err(error) => {
                    let error = GeminiInteractionsError::InvalidRequest(error.to_string());
                    return Ok(stream::failed_terminal_stream(
                        model_request_id,
                        FailureStage::BeforeStream,
                        error,
                    ));
                }
            };
            let response = match http_client.execute(request).await {
                Ok(response) => response,
                Err(error) => {
                    return Ok(stream::failed_terminal_stream(
                        model_request_id,
                        FailureStage::BeforeStream,
                        GeminiInteractionsError::Transport(error.to_string()),
                    ));
                }
            };
            let response_status = response.status();
            if !response_status.is_success() {
                let response_body = match response.text().await {
                    Ok(response_body) => response_body,
                    Err(error) => {
                        return Ok(stream::failed_terminal_stream(
                            model_request_id,
                            FailureStage::BeforeStream,
                            GeminiInteractionsError::Transport(error.to_string()),
                        ));
                    }
                };
                return match classify_response_failure(response_status, &response_body) {
                    Ok(()) => Ok(stream::context_limit_stream(model_request_id)),
                    Err(error) => Ok(stream::failed_terminal_stream(
                        model_request_id,
                        FailureStage::BeforeStream,
                        error,
                    )),
                };
            }

            let response_bytes = response
                .bytes_stream()
                .map(|result| {
                    result
                        .map(|bytes| bytes.to_vec())
                        .map_err(|error| GeminiInteractionsError::Transport(error.to_string()))
                })
                .boxed();
            Ok(stream::model_output_stream(
                response_bytes,
                model_request_id,
            ))
        }
        .boxed()
    }
}

fn classify_response_failure(
    status: StatusCode,
    body: &str,
) -> Result<(), GeminiInteractionsError> {
    if status == StatusCode::BAD_REQUEST && is_context_limit_error(body) {
        return Ok(());
    }

    Err(match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            GeminiInteractionsError::Authentication(body.to_owned())
        }
        StatusCode::TOO_MANY_REQUESTS => GeminiInteractionsError::RateLimited(body.to_owned()),
        StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::UNPROCESSABLE_ENTITY => {
            GeminiInteractionsError::InvalidRequest(body.to_owned())
        }
        _ => GeminiInteractionsError::Provider(format!(
            "Gemini Interactions returned {status}: {body}"
        )),
    })
}

fn is_context_limit_error(body: &str) -> bool {
    serde_json::from_str::<Value>(body)
        .ok()
        .is_some_and(|payload| is_context_limit_payload(&payload))
}

fn is_context_limit_payload(payload: &Value) -> bool {
    let error_code = payload
        .pointer("/error/code")
        .or_else(|| payload.pointer("/code"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let error_message = payload
        .pointer("/error/message")
        .or_else(|| payload.pointer("/message"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    [
        "context_length",
        "context_window",
        "maximum context",
        "too many tokens",
        "context_length_exceeded",
        "context_window_exceeded",
    ]
    .into_iter()
    .any(|needle| error_code.contains(needle) || error_message.contains(needle))
}

#[derive(Clone, Copy)]
enum FailureStage {
    BeforeStream,
    DuringStream,
}

fn provider_failure(
    error: &GeminiInteractionsError,
    failure_stage: FailureStage,
) -> (FailureCategory, String) {
    match error {
        GeminiInteractionsError::Authentication(_) => (
            FailureCategory::Authentication,
            "The model provider could not authenticate the invocation.".to_owned(),
        ),
        GeminiInteractionsError::RateLimited(_) => (
            FailureCategory::RateLimited,
            "The model provider rate-limited the invocation.".to_owned(),
        ),
        GeminiInteractionsError::Transport(_)
            if matches!(failure_stage, FailureStage::DuringStream) =>
        {
            (
                FailureCategory::StreamInterrupted,
                "The model response stream was interrupted.".to_owned(),
            )
        }
        GeminiInteractionsError::Transport(_) => (
            FailureCategory::Transport,
            "The model provider could not be reached.".to_owned(),
        ),
        GeminiInteractionsError::InvalidRequest(_) => (
            FailureCategory::InvalidRequest,
            "The model invocation request was invalid.".to_owned(),
        ),
        GeminiInteractionsError::InvalidResponse(_) => (
            FailureCategory::InvalidProviderResponse,
            "The model provider returned an invalid response.".to_owned(),
        ),
        GeminiInteractionsError::StreamInterrupted(_) => (
            FailureCategory::StreamInterrupted,
            "The model response stream was interrupted.".to_owned(),
        ),
        GeminiInteractionsError::Provider(_) => (
            FailureCategory::ProviderFailure,
            "The model provider failed the invocation.".to_owned(),
        ),
    }
}

fn failed_outcome(category: FailureCategory, message: &str) -> ModelOutcome {
    ModelOutcome::Failed {
        failure: OperationFailure::try_new(category, message.to_owned(), None)
            .expect("the terminal failure should be valid"),
    }
}

#[cfg(test)]
mod tests;
