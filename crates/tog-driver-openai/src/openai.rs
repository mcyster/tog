use std::collections::HashMap;
use std::collections::VecDeque;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream};
use futures_util::{FutureExt, StreamExt};
use reqwest::Client;
use reqwest::StatusCode;
use schemars::Schema;
use serde_json::{Map, Value, json};

use tog_conversation::{
    AssistantResponse, ConversationEvent, ConversationEventId, ConversationEventPayload,
    Instruction, InvalidAssistantResponse, InvalidModelResponse, InvalidModelSpecificEvent,
    InvalidToolRequest, ModelContinuation, ModelData, ModelId, ModelOutcome, ModelResponse,
    ModelSource, ModelSpecificEvent, ProviderId, ToolRequest, Usage, UserContent,
};
use tog_model_driver::{
    ModelDriver, ModelDriverError, ModelDriverOutput, ModelDriverOutputBatch, ModelOutputStream,
    TurnInput,
};
use tog_tool::{FailureCategory, OperationFailure, ToolName};

type ResponseByteStream = BoxStream<'static, Result<Vec<u8>, OpenAiError>>;
type ProviderOutputStream = BoxStream<'static, Result<ModelDriverEvent, OpenAiError>>;

const PROVIDER_PAYLOAD_VERSION: u32 = 1;

#[derive(Debug, Eq, PartialEq)]
pub enum OpenAiError {
    Authentication(String),
    RateLimited(String),
    Transport(String),
    InvalidRequest(String),
    InvalidResponse(String),
    StreamInterrupted(String),
    Provider(String),
}

impl Display for OpenAiError {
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

impl std::error::Error for OpenAiError {}

#[derive(Clone)]
enum ModelDriverEvent {
    AssistantResponse {
        content: String,
    },
    ModelSpecificEvent {
        event_type: String,
        message: Option<String>,
    },
    ToolRequest {
        tool_name: ToolName,
        arguments: Value,
        provider_call_id: Option<String>,
    },
    Terminal {
        outcome: ModelOutcome,
        continuation: ModelContinuation,
        usage: Option<Usage>,
    },
}

pub struct OpenAiModelDriver {
    http_client: Client,
    api_key: String,
    responses_url: String,
    source: ModelSource,
}

impl OpenAiModelDriver {
    pub fn from_environment(model: ModelId) -> Result<Self, OpenAiError> {
        let api_key = std::env::var("OPENAI_API_KEY")
            .map_err(|_| OpenAiError::Authentication("OPENAI_API_KEY must be set".to_owned()))?;
        let base_url = std::env::var("TOG_OPENAI_BASE_URL")
            .unwrap_or_else(|_| "https://api.openai.com/v1".to_owned());
        Ok(Self {
            http_client: Client::new(),
            api_key,
            responses_url: format!("{}/responses", base_url.trim_end_matches('/')),
            source: ModelSource::new(
                ProviderId::from_str("openai")
                    .expect("the OpenAI provider identifier should be valid"),
                model,
            ),
        })
    }
}

impl ModelDriver for OpenAiModelDriver {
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
        request_body.insert("input".to_owned(), semantic_input(events));
        let instructions = match input.instructions() {
            Ok(instructions) => instructions,
            Err(error) => return futures_util::future::ready(Err(error.into())).boxed(),
        };
        if let Some(rendered_instructions) = render_instructions(&instructions) {
            request_body.insert(
                "instructions".to_owned(),
                Value::String(rendered_instructions),
            );
        }
        let provider_tools = match input.tools() {
            Ok(toolset_definition) => toolset_definition
                .map(|toolset_definition| {
                    toolset_definition
                        .tools()
                        .iter()
                        .map(provider_tool)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            Err(error) => return futures_util::future::ready(Err(error.into())).boxed(),
        };
        if !provider_tools.is_empty() {
            request_body.insert("tools".to_owned(), Value::Array(provider_tools));
        }
        request_body.insert("reasoning".to_owned(), json!({ "summary": "auto" }));
        request_body.insert("stream".to_owned(), Value::Bool(true));
        request_body.insert("store".to_owned(), Value::Bool(true));

        let request = self
            .http_client
            .post(&self.responses_url)
            .bearer_auth(&self.api_key)
            .json(&request_body)
            .build();
        let http_client = self.http_client.clone();
        async move {
            let request = match request {
                Ok(request) => request,
                Err(error) => {
                    let error = OpenAiError::InvalidRequest(error.to_string());
                    return Ok(failed_terminal_stream(
                        model_request_id,
                        FailureStage::BeforeStream,
                        error,
                    ));
                }
            };
            let response = match http_client.execute(request).await {
                Ok(response) => response,
                Err(error) => {
                    return Ok(failed_terminal_stream(
                        model_request_id,
                        FailureStage::BeforeStream,
                        OpenAiError::Transport(error.to_string()),
                    ));
                }
            };
            let response_status = response.status();
            if !response_status.is_success() {
                let response_body = match response.text().await {
                    Ok(response_body) => response_body,
                    Err(error) => {
                        return Ok(failed_terminal_stream(
                            model_request_id,
                            FailureStage::BeforeStream,
                            OpenAiError::Transport(error.to_string()),
                        ));
                    }
                };
                return match classify_response_failure(response_status, response_body) {
                    Ok(()) => Ok(context_limit_stream(model_request_id)),
                    Err(error) => Ok(failed_terminal_stream(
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
                        .map_err(|error| OpenAiError::Transport(error.to_string()))
                })
                .boxed();
            Ok(conversation_event_stream(
                model_output_stream(response_bytes),
                model_request_id,
            ))
        }
        .boxed()
    }
}

fn semantic_input(events: &[ConversationEvent]) -> Value {
    let provider_call_ids = provider_tool_call_ids(events);
    let input =
        events
            .iter()
            .filter_map(|event| match event.payload() {
                ConversationEventPayload::User(user) => {
                    let text = user
                        .content()
                        .iter()
                        .map(|content| match content {
                            UserContent::Text(text) => text.as_str(),
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    Some(json!({ "role": "user", "content": text }))
                }
                ConversationEventPayload::AssistantResponse(response) => {
                    Some(json!({ "role": "assistant", "content": response.content() }))
                }
                ConversationEventPayload::ToolRequest(request) => Some(
                    provider_tool_request_input(event, request, &provider_call_ids),
                ),
                ConversationEventPayload::ToolResponse(response) => {
                    Some(provider_tool_response_input(response, &provider_call_ids))
                }
                ConversationEventPayload::TurnStart(_)
                | ConversationEventPayload::TurnEnd(_)
                | ConversationEventPayload::ModelRequest(_)
                | ConversationEventPayload::ModelResponse(_)
                | ConversationEventPayload::ModelSpecificEvent(_)
                | ConversationEventPayload::Automation(_)
                | ConversationEventPayload::Context(_)
                | ConversationEventPayload::InstructionSet(_)
                | ConversationEventPayload::InstructionUnset(_)
                | ConversationEventPayload::Tools(_) => None,
            })
            .collect::<Vec<_>>();
    Value::Array(input)
}

fn provider_tool(definition: &tog_tool::ToolDefinition) -> Value {
    json!({
        "type": "function",
        "name": definition.name().as_str(),
        "description": definition.description().unwrap_or_default(),
        "parameters": provider_schema(definition.input_schema()),
    })
}

fn provider_schema(schema: &Schema) -> Value {
    let mut schema = schema.as_value().clone();
    if let Value::Object(schema_object) = &mut schema {
        schema_object.remove("$schema");
    }
    schema
}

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

fn provider_tool_call_ids(events: &[ConversationEvent]) -> HashMap<ConversationEventId, String> {
    events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::ToolRequest(request) => {
                Some((event.id(), provider_tool_call_id(request)))
            }
            _ => None,
        })
        .collect()
}

fn provider_tool_call_id(request: &ToolRequest) -> String {
    request
        .data()
        .and_then(|data| data.content().get("call_id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_default()
}

fn provider_tool_request_input(
    conversation_event: &ConversationEvent,
    request: &ToolRequest,
    provider_call_ids: &HashMap<ConversationEventId, String>,
) -> Value {
    let call_id = provider_call_ids
        .get(&conversation_event.id())
        .cloned()
        .unwrap_or_else(|| conversation_event.id().to_string());
    json!({
        "type": "function_call",
        "call_id": call_id,
        "name": request.tool_name().as_str(),
        "arguments": serde_json::to_string(request.arguments())
            .expect("the tool request arguments should serialize"),
    })
}

fn provider_tool_response_input(
    response: &tog_conversation::ToolResponse,
    provider_call_ids: &HashMap<ConversationEventId, String>,
) -> Value {
    let call_id = provider_call_ids
        .get(&response.tool_request_id())
        .cloned()
        .unwrap_or_else(|| response.tool_request_id().to_string());
    json!({
        "type": "function_call_output",
        "call_id": call_id,
        "output": serde_json::to_string(response.outcome())
            .expect("the tool response outcome should serialize"),
    })
}

fn classify_response_failure(status: StatusCode, body: String) -> Result<(), OpenAiError> {
    if status == StatusCode::BAD_REQUEST && is_context_limit_error(&body) {
        return Ok(());
    }

    Err(match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => OpenAiError::Authentication(body),
        StatusCode::TOO_MANY_REQUESTS => OpenAiError::RateLimited(body),
        StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::UNPROCESSABLE_ENTITY => {
            OpenAiError::InvalidRequest(body)
        }
        _ => OpenAiError::Provider(format!("OpenAI Responses returned {status}: {body}")),
    })
}

fn is_context_limit_error(body: &str) -> bool {
    serde_json::from_str::<Value>(body)
        .ok()
        .is_some_and(|payload| is_context_limit_payload(&payload))
}

fn is_context_limit_payload(payload: &Value) -> bool {
    ["/code", "/error/code", "/response/error/code"]
        .into_iter()
        .filter_map(|pointer| payload.pointer(pointer).and_then(Value::as_str))
        .any(|code| matches!(code, "context_length_exceeded" | "context_window_exceeded"))
}

fn context_limit_stream(model_request_id: ConversationEventId) -> ModelOutputStream {
    terminal_model_output(
        stream::once(async move {
            Ok(ModelDriverEvent::Terminal {
                outcome: failed_outcome(
                    FailureCategory::ContextLimitExceeded,
                    "The model context limit was exceeded.",
                ),
                continuation: ModelContinuation::Complete,
                usage: None,
            })
        })
        .boxed(),
        model_request_id,
    )
}

#[derive(Clone, Copy)]
enum FailureStage {
    BeforeStream,
    DuringStream,
}

fn failed_terminal_stream(
    model_request_id: ConversationEventId,
    failure_stage: FailureStage,
    error: OpenAiError,
) -> ModelOutputStream {
    let (category, message) = provider_failure(&error, failure_stage);
    terminal_model_output(
        stream::once(async move {
            Ok(ModelDriverEvent::Terminal {
                outcome: failed_outcome(category, &message),
                continuation: ModelContinuation::Complete,
                usage: None,
            })
        })
        .boxed(),
        model_request_id,
    )
}

fn failed_outcome(category: FailureCategory, message: &str) -> ModelOutcome {
    ModelOutcome::Failed {
        failure: OperationFailure::try_new(category, message.to_owned(), None)
            .expect("the terminal failure should be valid"),
    }
}

fn provider_failure(error: &OpenAiError, failure_stage: FailureStage) -> (FailureCategory, String) {
    match error {
        OpenAiError::Authentication(_) => (
            FailureCategory::Authentication,
            "The model provider could not authenticate the invocation.".to_owned(),
        ),
        OpenAiError::RateLimited(_) => (
            FailureCategory::RateLimited,
            "The model provider rate-limited the invocation.".to_owned(),
        ),
        OpenAiError::Transport(_) if matches!(failure_stage, FailureStage::DuringStream) => (
            FailureCategory::StreamInterrupted,
            "The model response stream was interrupted.".to_owned(),
        ),
        OpenAiError::Transport(_) => (
            FailureCategory::Transport,
            "The model provider could not be reached.".to_owned(),
        ),
        OpenAiError::InvalidRequest(_) => (
            FailureCategory::InvalidRequest,
            "The model invocation request was invalid.".to_owned(),
        ),
        OpenAiError::InvalidResponse(_) => (
            FailureCategory::InvalidProviderResponse,
            "The model provider returned an invalid response.".to_owned(),
        ),
        OpenAiError::StreamInterrupted(_) => (
            FailureCategory::StreamInterrupted,
            "The model response stream was interrupted.".to_owned(),
        ),
        OpenAiError::Provider(_) => (
            FailureCategory::ProviderFailure,
            "The model provider failed the invocation.".to_owned(),
        ),
    }
}

struct ConversationEventStreamState {
    provider_events: ProviderOutputStream,
    model_request_id: ConversationEventId,
    pending_batches: VecDeque<ModelDriverOutputBatch>,
    terminated: bool,
}

fn conversation_event_stream(
    provider_events: ProviderOutputStream,
    model_request_id: ConversationEventId,
) -> ModelOutputStream {
    stream::unfold(
        ConversationEventStreamState {
            provider_events,
            model_request_id,
            pending_batches: VecDeque::new(),
            terminated: false,
        },
        |mut state| async move {
            if let Some(batch) = state.pending_batches.pop_front() {
                return Some((Ok(batch), state));
            }
            if state.terminated {
                return None;
            }
            match state.provider_events.next().await {
                Some(Ok(driver_event)) => {
                    if let Err(error) = translate_model_driver_event(
                        driver_event,
                        state.model_request_id,
                        &mut state,
                    ) {
                        fail_stream(&mut state, error);
                    }
                    state
                        .pending_batches
                        .pop_front()
                        .map(|batch| (Ok(batch), state))
                }
                Some(Err(error)) => {
                    fail_stream(&mut state, error);
                    state
                        .pending_batches
                        .pop_front()
                        .map(|batch| (Ok(batch), state))
                }
                None => None,
            }
        },
    )
    .boxed()
}

fn terminal_model_output(
    provider_events: ProviderOutputStream,
    model_request_id: ConversationEventId,
) -> ModelOutputStream {
    conversation_event_stream(provider_events, model_request_id)
}

fn fail_stream(state: &mut ConversationEventStreamState, error: OpenAiError) {
    let (category, message) = provider_failure(&error, FailureStage::DuringStream);
    let response = terminal_model_response(
        state.model_request_id,
        failed_outcome(category, &message),
        ModelContinuation::Complete,
        None,
    )
    .expect("the failed terminal model response should be valid");
    state.pending_batches = VecDeque::from([ModelDriverOutputBatch::from(
        ModelDriverOutput::ModelResponse(response),
    )]);
    state.terminated = true;
}

fn terminal_model_response(
    model_request_id: ConversationEventId,
    outcome: ModelOutcome,
    continuation: ModelContinuation,
    usage: Option<Usage>,
) -> Result<ModelResponse, InvalidModelResponse> {
    ModelResponse::new(model_request_id, Vec::new(), outcome, continuation, usage)
}

fn translate_model_driver_event(
    driver_event: ModelDriverEvent,
    model_request_id: ConversationEventId,
    state: &mut ConversationEventStreamState,
) -> Result<(), OpenAiError> {
    let output = match driver_event {
        ModelDriverEvent::AssistantResponse { content } => ModelDriverOutput::AssistantResponse(
            AssistantResponse::new(model_request_id, content)
                .map_err(invalid_assistant_response)?,
        ),
        ModelDriverEvent::ModelSpecificEvent {
            event_type,
            message,
        } => ModelDriverOutput::ModelSpecificEvent(
            ModelSpecificEvent::new(
                model_request_id,
                event_type,
                PROVIDER_PAYLOAD_VERSION,
                json!({}),
                message,
            )
            .map_err(invalid_model_specific_event)?,
        ),
        ModelDriverEvent::ToolRequest {
            tool_name,
            arguments,
            provider_call_id,
        } => {
            let data = provider_call_id
                .map(|call_id| {
                    ModelData::new(Map::from_iter([(
                        "call_id".to_owned(),
                        Value::String(call_id),
                    )]))
                })
                .transpose()
                .map_err(|error| OpenAiError::InvalidResponse(error.to_string()))?;
            ModelDriverOutput::ToolRequest(
                ToolRequest::try_new(model_request_id, tool_name, arguments, data)
                    .map_err(invalid_tool_request)?,
            )
        }
        ModelDriverEvent::Terminal {
            outcome,
            continuation,
            usage,
        } => {
            let response = terminal_model_response(model_request_id, outcome, continuation, usage)
                .map_err(invalid_model_response)?;
            state.pending_batches = VecDeque::from([ModelDriverOutputBatch::from(
                ModelDriverOutput::ModelResponse(response),
            )]);
            state.terminated = true;
            return Ok(());
        }
    };
    state
        .pending_batches
        .push_back(ModelDriverOutputBatch::from(output));
    Ok(())
}

fn invalid_assistant_response(error: InvalidAssistantResponse) -> OpenAiError {
    OpenAiError::InvalidResponse(error.to_string())
}

fn invalid_model_specific_event(error: InvalidModelSpecificEvent) -> OpenAiError {
    OpenAiError::InvalidResponse(error.to_string())
}

fn invalid_tool_request(error: InvalidToolRequest) -> OpenAiError {
    OpenAiError::InvalidResponse(error.to_string())
}

fn invalid_model_response(error: InvalidModelResponse) -> OpenAiError {
    OpenAiError::InvalidResponse(error.to_string())
}

#[derive(Default)]
struct ResponseState {
    assistant_outputs: Vec<AccumulatedText>,
    refusal_outputs: Vec<AccumulatedText>,
    reasoning_outputs: Vec<AccumulatedText>,
    reasoning_summaries: Vec<AccumulatedText>,
    function_calls: Vec<AccumulatedFunctionCall>,
    completed: bool,
}

struct AccumulatedFunctionCall {
    key: String,
    call_id: Option<String>,
    name: Option<String>,
    completed_arguments: Option<String>,
    emitted: bool,
}

struct AccumulatedText {
    key: String,
    streamed_text: String,
    completed_text: Option<String>,
    emitted: bool,
}

struct ServerSentEvent {
    name: Option<String>,
    data: String,
}

#[derive(Default)]
struct ServerSentEventDecoder {
    bytes: Vec<u8>,
    event_name: Option<String>,
    data_lines: Vec<String>,
    events: VecDeque<ServerSentEvent>,
}

impl ServerSentEventDecoder {
    fn push(&mut self, bytes: &[u8]) -> Result<(), OpenAiError> {
        self.bytes.extend_from_slice(bytes);
        while let Some(newline_position) = self.bytes.iter().position(|byte| *byte == b'\n') {
            let mut line = self.bytes.drain(..=newline_position).collect::<Vec<_>>();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.process_line(line)?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), OpenAiError> {
        if !self.bytes.is_empty() {
            let mut line = std::mem::take(&mut self.bytes);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.process_line(line)?;
        }
        self.dispatch_event();
        Ok(())
    }

    fn process_line(&mut self, line: Vec<u8>) -> Result<(), OpenAiError> {
        let line = String::from_utf8(line)
            .map_err(|error| OpenAiError::InvalidResponse(error.to_string()))?;
        if line.is_empty() {
            self.dispatch_event();
            return Ok(());
        }
        if line.starts_with(':') {
            return Ok(());
        }

        let (field, value) = line
            .split_once(':')
            .map_or((line.as_str(), ""), |(field, value)| {
                (field, value.strip_prefix(' ').unwrap_or(value))
            });
        match field {
            "event" => self.event_name = Some(value.to_owned()),
            "data" => self.data_lines.push(value.to_owned()),
            _ => {}
        }
        Ok(())
    }

    fn dispatch_event(&mut self) {
        if !self.data_lines.is_empty() {
            self.events.push_back(ServerSentEvent {
                name: self.event_name.take(),
                data: self.data_lines.join("\n"),
            });
            self.data_lines.clear();
        } else {
            self.event_name = None;
        }
    }
}

struct OpenAiStreamState {
    response_bytes: ResponseByteStream,
    decoder: ServerSentEventDecoder,
    response: ResponseState,
    model_outputs: VecDeque<ModelDriverEvent>,
    response_end: Option<ResponseEnd>,
    terminated: bool,
}

#[derive(Clone, Copy)]
enum ResponseEnd {
    BodyEnded,
    DoneSentinel,
}

fn model_output_stream(response_bytes: ResponseByteStream) -> ProviderOutputStream {
    let state = OpenAiStreamState {
        response_bytes,
        decoder: ServerSentEventDecoder::default(),
        response: ResponseState::default(),
        model_outputs: VecDeque::new(),
        response_end: None,
        terminated: false,
    };

    stream::unfold(state, |mut state| async move {
        loop {
            if let Some(model_output) = state.model_outputs.pop_front() {
                return Some((Ok(model_output), state));
            }
            if state.terminated {
                return None;
            }
            if let Some(server_sent_event) = state.decoder.events.pop_front() {
                match process_event(server_sent_event, &mut state.response) {
                    Ok(ProcessEventResult::Outputs(model_outputs)) => {
                        if state.response.completed {
                            state.terminated = true;
                        }
                        state.model_outputs.extend(model_outputs);
                    }
                    Ok(ProcessEventResult::Done) => {
                        state.decoder.events.clear();
                        state.response_end = Some(ResponseEnd::DoneSentinel);
                    }
                    Err(error) => {
                        state.terminated = true;
                        return Some((Err(error), state));
                    }
                }
                continue;
            }
            if let Some(response_end) = state.response_end {
                state.terminated = true;
                if state.response.completed {
                    return None;
                }
                let error = match response_end {
                    ResponseEnd::BodyEnded => OpenAiError::StreamInterrupted(
                        "the response body ended before response.completed".to_owned(),
                    ),
                    ResponseEnd::DoneSentinel => OpenAiError::InvalidResponse(
                        "response.completed was not received before [DONE]".to_owned(),
                    ),
                };
                return Some((Err(error), state));
            }

            match state.response_bytes.next().await {
                Some(Ok(bytes)) => {
                    if let Err(error) = state.decoder.push(&bytes) {
                        state.terminated = true;
                        return Some((Err(error), state));
                    }
                }
                Some(Err(error)) => {
                    state.terminated = true;
                    return Some((Err(error), state));
                }
                None => {
                    if let Err(error) = state.decoder.finish() {
                        state.terminated = true;
                        return Some((Err(error), state));
                    }
                    state.response_end = Some(ResponseEnd::BodyEnded);
                }
            }
        }
    })
    .boxed()
}

enum ProcessEventResult {
    Outputs(Vec<ModelDriverEvent>),
    Done,
}

fn process_event(
    server_sent_event: ServerSentEvent,
    response_state: &mut ResponseState,
) -> Result<ProcessEventResult, OpenAiError> {
    if server_sent_event.data == "[DONE]" {
        return Ok(ProcessEventResult::Done);
    }

    let payload: Value = serde_json::from_str(&server_sent_event.data)
        .map_err(|error| OpenAiError::InvalidResponse(error.to_string()))?;
    let payload_event_type = match payload.get("type") {
        Some(Value::String(event_type)) => Some(event_type.clone()),
        Some(_) => {
            return Err(OpenAiError::InvalidResponse(
                "an OpenAI stream event contained a non-string type".to_owned(),
            ));
        }
        None => None,
    };
    if let (Some(payload_event_type), Some(server_sent_event_name)) =
        (&payload_event_type, &server_sent_event.name)
        && payload_event_type != server_sent_event_name
    {
        return Err(OpenAiError::InvalidResponse(format!(
            "OpenAI stream event type {server_sent_event_name} did not match payload type {payload_event_type}"
        )));
    }
    let event_type = payload_event_type
        .or(server_sent_event.name)
        .unwrap_or_else(|| "unknown".to_owned());

    if response_state.completed
        && !matches!(
            event_type.as_str(),
            "error" | "response.failed" | "response.completed"
        )
    {
        return Err(OpenAiError::InvalidResponse(format!(
            "OpenAI stream emitted {event_type} after response.completed"
        )));
    }

    let model_events = match event_type.as_str() {
        "response.output_text.delta" => {
            let key = semantic_output_key(&payload, &["output_index", "content_index"])?;
            append_delta(
                &payload,
                accumulated_text(&mut response_state.assistant_outputs, key)?,
            )?;
            Vec::new()
        }
        "response.refusal.delta" => {
            let key = semantic_output_key(&payload, &["output_index", "content_index"])?;
            append_delta(
                &payload,
                accumulated_text(&mut response_state.refusal_outputs, key)?,
            )?;
            Vec::new()
        }
        "response.output_text.done" => {
            let key = semantic_output_key(&payload, &["output_index", "content_index"])?;
            complete_text(
                &payload,
                "text",
                accumulated_text(&mut response_state.assistant_outputs, key.clone())?,
            )?;
            emit_assistant_response(&mut response_state.assistant_outputs, &key)?
                .into_iter()
                .collect()
        }
        "response.refusal.done" => {
            let key = semantic_output_key(&payload, &["output_index", "content_index"])?;
            complete_text(
                &payload,
                "refusal",
                accumulated_text(&mut response_state.refusal_outputs, key.clone())?,
            )?;
            let emitted = emit_refusal(&mut response_state.refusal_outputs, &key)?;
            if emitted.is_some() {
                response_state.completed = true;
            }
            emitted.into_iter().collect()
        }
        "response.reasoning_text.delta" => {
            let key = semantic_output_key(&payload, &["output_index", "content_index"])?;
            append_delta(
                &payload,
                accumulated_text(&mut response_state.reasoning_outputs, key)?,
            )?;
            Vec::new()
        }
        "response.reasoning_text.done" => {
            let key = semantic_output_key(&payload, &["output_index", "content_index"])?;
            complete_text(
                &payload,
                "text",
                accumulated_text(&mut response_state.reasoning_outputs, key.clone())?,
            )?;
            emit_reasoning(&mut response_state.reasoning_outputs, &key)?
                .into_iter()
                .collect()
        }
        "response.reasoning_summary_text.delta" => {
            let key = semantic_output_key(&payload, &["output_index", "summary_index"])?;
            append_delta(
                &payload,
                accumulated_text(&mut response_state.reasoning_summaries, key)?,
            )?;
            Vec::new()
        }
        "response.reasoning_summary_text.done" => {
            let key = semantic_output_key(&payload, &["output_index", "summary_index"])?;
            complete_text(
                &payload,
                "text",
                accumulated_text(&mut response_state.reasoning_summaries, key.clone())?,
            )?;
            emit_reasoning_summary(&mut response_state.reasoning_summaries, &key)?
                .into_iter()
                .collect()
        }
        "response.output_item.added" => {
            register_function_call(&payload, &mut response_state.function_calls)?;
            Vec::new()
        }
        "response.function_call_arguments.done" => {
            let key = semantic_output_key(&payload, &["output_index"])?;
            complete_function_call_arguments(&payload, &mut response_state.function_calls, &key)?;
            emit_function_call(&mut response_state.function_calls, &key)?
                .into_iter()
                .collect()
        }
        "response.output_item.done" => complete_function_call_item(&payload, response_state)?,
        "response.completed" => complete_response(response_state, &payload)?,
        "error" | "response.failed" if is_context_limit_payload(&payload) => {
            response_state.completed = true;
            vec![model_context_limit_exceeded()?]
        }
        "error" | "response.failed" => {
            return Err(OpenAiError::Provider(format!(
                "OpenAI stream emitted {event_type}: {payload}"
            )));
        }
        _ => Vec::new(),
    };
    Ok(ProcessEventResult::Outputs(model_events))
}

fn complete_response(
    response_state: &mut ResponseState,
    payload: &Value,
) -> Result<Vec<ModelDriverEvent>, OpenAiError> {
    if response_state.completed {
        return Err(OpenAiError::InvalidResponse(
            "response.completed was received more than once".to_owned(),
        ));
    }
    if !payload.get("response").is_some_and(Value::is_object) {
        return Err(OpenAiError::InvalidResponse(
            "response.completed did not contain an OpenAI response object".to_owned(),
        ));
    }

    let mut model_events = Vec::new();
    model_events.extend(emit_remaining_reasoning(
        &mut response_state.reasoning_outputs,
    )?);
    model_events.extend(emit_remaining_reasoning_summaries(
        &mut response_state.reasoning_summaries,
    )?);
    model_events.extend(emit_remaining_refusals(
        &mut response_state.refusal_outputs,
    )?);
    if let Some(refusal) = model_events.iter().find(|event| {
        matches!(
            event,
            ModelDriverEvent::Terminal {
                outcome: ModelOutcome::Failed { failure },
                ..
            } if failure.category() == FailureCategory::Refusal
        )
    }) {
        return Ok(vec![refusal.clone()]);
    }
    model_events.extend(emit_remaining_assistant_responses(
        &mut response_state.assistant_outputs,
    )?);
    let completed_content = completed_response_content(payload)?;
    for completed_output in completed_content.assistant_outputs {
        if !completed_output_already_emitted(
            &response_state.assistant_outputs,
            &completed_output.key,
        ) {
            model_events.push(assistant_response(completed_output.text)?);
        }
    }
    for completed_function_call in completed_content.function_calls {
        upsert_function_call(
            &mut response_state.function_calls,
            completed_function_call.key.clone(),
            completed_function_call.call_id,
            completed_function_call.name,
            Some(completed_function_call.arguments),
        );
        if let Some(event) = emit_function_call(
            &mut response_state.function_calls,
            &completed_function_call.key,
        )? {
            model_events.push(event);
        }
    }
    if response_state
        .function_calls
        .iter()
        .any(|function_call| !function_call.emitted)
    {
        return Err(OpenAiError::InvalidResponse(
            "the completed response contained an incomplete function call".to_owned(),
        ));
    }
    let has_completed_model_output = response_state
        .assistant_outputs
        .iter()
        .any(|output| output.emitted)
        || response_state
            .function_calls
            .iter()
            .any(|function_call| function_call.emitted)
        || model_events.iter().any(|event| {
            matches!(
                event,
                ModelDriverEvent::AssistantResponse { .. } | ModelDriverEvent::ToolRequest { .. }
            )
        });
    if !has_completed_model_output {
        return Err(OpenAiError::InvalidResponse(
            "the completed response contained no model message".to_owned(),
        ));
    }
    let continuation = if response_state
        .function_calls
        .iter()
        .any(|function_call| function_call.emitted)
    {
        ModelContinuation::Continue
    } else {
        ModelContinuation::Complete
    };
    let usage = completed_usage(payload);
    model_events.push(ModelDriverEvent::Terminal {
        outcome: ModelOutcome::Succeeded,
        continuation,
        usage,
    });
    response_state.completed = true;
    Ok(model_events)
}

fn completed_usage(payload: &Value) -> Option<Usage> {
    let usage = payload.get("response")?.get("usage")?;
    let input_tokens = usage.get("input_tokens")?.as_u64()?;
    let output_tokens = usage.get("output_tokens")?.as_u64()?;
    Some(Usage::new(input_tokens, output_tokens))
}

fn emit_reasoning(
    reasoning_outputs: &mut [AccumulatedText],
    key: &str,
) -> Result<Option<ModelDriverEvent>, OpenAiError> {
    let output = un_emitted_text(reasoning_outputs, key)?;
    let Some(reasoning_text) = preferred_text(&output.streamed_text, &output.completed_text) else {
        return Ok(None);
    };
    let model_event = ModelDriverEvent::ModelSpecificEvent {
        event_type: "reasoning".to_owned(),
        message: Some(reasoning_text),
    };
    output.emitted = true;
    Ok(Some(model_event))
}

fn emit_reasoning_summary(
    reasoning_summaries: &mut [AccumulatedText],
    key: &str,
) -> Result<Option<ModelDriverEvent>, OpenAiError> {
    let output = un_emitted_text(reasoning_summaries, key)?;
    let Some(reasoning_summary) = preferred_text(&output.streamed_text, &output.completed_text)
    else {
        return Ok(None);
    };
    let model_event = ModelDriverEvent::ModelSpecificEvent {
        event_type: "reasoning_summary".to_owned(),
        message: Some(reasoning_summary),
    };
    output.emitted = true;
    Ok(Some(model_event))
}

fn emit_assistant_response(
    assistant_outputs: &mut [AccumulatedText],
    key: &str,
) -> Result<Option<ModelDriverEvent>, OpenAiError> {
    let output = un_emitted_text(assistant_outputs, key)?;
    let assistant_text = preferred_text(&output.streamed_text, &output.completed_text);
    let Some(assistant_text) = assistant_text else {
        return Ok(None);
    };
    let model_event = ModelDriverEvent::AssistantResponse {
        content: assistant_text,
    };
    output.emitted = true;
    Ok(Some(model_event))
}

fn emit_refusal(
    refusal_outputs: &mut [AccumulatedText],
    key: &str,
) -> Result<Option<ModelDriverEvent>, OpenAiError> {
    let output = un_emitted_text(refusal_outputs, key)?;
    let refusal = preferred_text(&output.streamed_text, &output.completed_text);
    let Some(refusal) = refusal else {
        return Ok(None);
    };
    let model_event = ModelDriverEvent::Terminal {
        outcome: failed_outcome(FailureCategory::Refusal, &refusal),
        continuation: ModelContinuation::Complete,
        usage: None,
    };
    output.emitted = true;
    Ok(Some(model_event))
}

fn emit_remaining_reasoning(
    outputs: &mut [AccumulatedText],
) -> Result<Vec<ModelDriverEvent>, OpenAiError> {
    let keys = un_emitted_keys(outputs);
    keys.into_iter()
        .filter_map(|key| emit_reasoning(outputs, &key).transpose())
        .collect()
}

fn emit_remaining_reasoning_summaries(
    outputs: &mut [AccumulatedText],
) -> Result<Vec<ModelDriverEvent>, OpenAiError> {
    let keys = un_emitted_keys(outputs);
    keys.into_iter()
        .filter_map(|key| emit_reasoning_summary(outputs, &key).transpose())
        .collect()
}

fn emit_remaining_assistant_responses(
    outputs: &mut [AccumulatedText],
) -> Result<Vec<ModelDriverEvent>, OpenAiError> {
    let keys = un_emitted_keys(outputs);
    keys.into_iter()
        .filter_map(|key| emit_assistant_response(outputs, &key).transpose())
        .collect()
}

fn emit_remaining_refusals(
    outputs: &mut [AccumulatedText],
) -> Result<Vec<ModelDriverEvent>, OpenAiError> {
    let keys = un_emitted_keys(outputs);
    keys.into_iter()
        .filter_map(|key| emit_refusal(outputs, &key).transpose())
        .collect()
}

fn register_function_call(
    payload: &Value,
    function_calls: &mut Vec<AccumulatedFunctionCall>,
) -> Result<(), OpenAiError> {
    let Some(item) = payload.get("item") else {
        return Ok(());
    };
    if item.get("type").and_then(Value::as_str) != Some("function_call") {
        return Ok(());
    }
    let key = semantic_output_key(payload, &["output_index"])?;
    let call_id = item
        .get("call_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let name = item.get("name").and_then(Value::as_str).map(str::to_owned);
    let completed_arguments = completed_function_call_arguments(item)?;
    upsert_function_call(function_calls, key, call_id, name, completed_arguments);
    Ok(())
}

fn complete_function_call_arguments(
    payload: &Value,
    function_calls: &mut Vec<AccumulatedFunctionCall>,
    key: &str,
) -> Result<(), OpenAiError> {
    let arguments = payload
        .get("arguments")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            OpenAiError::InvalidResponse(
                "a completed function call did not contain string arguments".to_owned(),
            )
        })?
        .to_owned();
    if let Some(function_call) = function_calls
        .iter_mut()
        .find(|function_call| function_call.key == key)
    {
        function_call.completed_arguments = Some(arguments);
    } else {
        function_calls.push(AccumulatedFunctionCall {
            key: key.to_owned(),
            call_id: None,
            name: None,
            completed_arguments: Some(arguments),
            emitted: false,
        });
    }
    Ok(())
}

fn complete_function_call_item(
    payload: &Value,
    response_state: &mut ResponseState,
) -> Result<Vec<ModelDriverEvent>, OpenAiError> {
    let Some(item) = payload.get("item") else {
        return Ok(Vec::new());
    };
    if item.get("type").and_then(Value::as_str) != Some("function_call") {
        return Ok(Vec::new());
    }
    let key = semantic_output_key(payload, &["output_index"])?;
    let call_id = item
        .get("call_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let name = item.get("name").and_then(Value::as_str).map(str::to_owned);
    let completed_arguments = item
        .get("arguments")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            OpenAiError::InvalidResponse(
                "a completed function call did not contain string arguments".to_owned(),
            )
        })?
        .to_owned();
    upsert_function_call(
        &mut response_state.function_calls,
        key.clone(),
        call_id,
        name,
        Some(completed_arguments),
    );
    Ok(
        emit_function_call(&mut response_state.function_calls, &key)?
            .into_iter()
            .collect(),
    )
}

fn completed_function_call_arguments(item: &Value) -> Result<Option<String>, OpenAiError> {
    match item.get("arguments") {
        Some(Value::String(arguments)) if !arguments.trim().is_empty() => {
            Ok(Some(arguments.clone()))
        }
        Some(Value::String(_)) | None => Ok(None),
        Some(_) => Err(OpenAiError::InvalidResponse(
            "a function call contained non-string arguments".to_owned(),
        )),
    }
}

fn upsert_function_call(
    function_calls: &mut Vec<AccumulatedFunctionCall>,
    key: String,
    call_id: Option<String>,
    name: Option<String>,
    completed_arguments: Option<String>,
) {
    if let Some(function_call) = function_calls
        .iter_mut()
        .find(|function_call| function_call.key == key)
    {
        if function_call.call_id.is_none() {
            function_call.call_id = call_id;
        }
        if function_call.name.is_none() {
            function_call.name = name;
        }
        if completed_arguments.is_some() {
            function_call.completed_arguments = completed_arguments;
        }
        return;
    }
    function_calls.push(AccumulatedFunctionCall {
        key,
        call_id,
        name,
        completed_arguments,
        emitted: false,
    });
}

fn emit_function_call(
    function_calls: &mut [AccumulatedFunctionCall],
    key: &str,
) -> Result<Option<ModelDriverEvent>, OpenAiError> {
    let function_call = function_calls
        .iter_mut()
        .find(|function_call| function_call.key == key)
        .ok_or_else(|| {
            OpenAiError::InvalidResponse(format!(
                "a function call event referenced an unknown call {key}"
            ))
        })?;
    if function_call.emitted {
        return Ok(None);
    }
    let Some(completed_arguments) = function_call.completed_arguments.as_deref() else {
        return Ok(None);
    };
    let name = function_call.name.clone().ok_or_else(|| {
        OpenAiError::InvalidResponse("a completed function call did not contain a name".to_owned())
    })?;
    let arguments = parse_function_call_arguments(completed_arguments)?;
    function_call.emitted = true;
    Ok(Some(ModelDriverEvent::ToolRequest {
        tool_name: ToolName::try_new(name)
            .map_err(|error| OpenAiError::InvalidResponse(error.to_string()))?,
        arguments,
        provider_call_id: function_call.call_id.clone(),
    }))
}

fn parse_function_call_arguments(arguments: &str) -> Result<Value, OpenAiError> {
    if arguments.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_str(arguments).map_err(|error| {
        OpenAiError::InvalidResponse(format!(
            "a function call contained invalid JSON arguments: {error}"
        ))
    })
}

fn assistant_response(content: String) -> Result<ModelDriverEvent, OpenAiError> {
    Ok(ModelDriverEvent::AssistantResponse { content })
}

fn model_context_limit_exceeded() -> Result<ModelDriverEvent, OpenAiError> {
    Ok(ModelDriverEvent::Terminal {
        outcome: failed_outcome(
            FailureCategory::ContextLimitExceeded,
            "The model context limit was exceeded.",
        ),
        continuation: ModelContinuation::Complete,
        usage: None,
    })
}

fn semantic_output_key(payload: &Value, indexes: &[&str]) -> Result<String, OpenAiError> {
    let mut key_parts = Vec::new();
    for index_name in indexes {
        if let Some(index) = payload.get(index_name) {
            let index = index.as_u64().ok_or_else(|| {
                OpenAiError::InvalidResponse(format!(
                    "an OpenAI semantic event contained an invalid {index_name}"
                ))
            })?;
            key_parts.push(format!("{index_name}={index}"));
        }
    }
    if !key_parts.is_empty() && key_parts.len() != indexes.len() {
        return Err(OpenAiError::InvalidResponse(
            "an OpenAI semantic event contained incomplete output indexes".to_owned(),
        ));
    }
    if key_parts.len() == indexes.len() {
        return Ok(key_parts.join(";"));
    }

    match payload.get("item_id") {
        Some(Value::String(item_id)) => Ok(format!("item_id={item_id}")),
        Some(_) => Err(OpenAiError::InvalidResponse(
            "an OpenAI semantic event contained a non-string item_id".to_owned(),
        )),
        None => Ok("default".to_owned()),
    }
}

fn accumulated_text(
    outputs: &mut Vec<AccumulatedText>,
    key: String,
) -> Result<&mut AccumulatedText, OpenAiError> {
    if let Some(position) = outputs.iter().position(|output| output.key == key) {
        return Ok(&mut outputs[position]);
    }
    if (key == "default" && !outputs.is_empty())
        || (key != "default" && outputs.iter().any(|output| output.key == "default"))
    {
        return Err(OpenAiError::InvalidResponse(
            "OpenAI semantic output identity changed while streaming".to_owned(),
        ));
    }
    outputs.push(AccumulatedText {
        key,
        streamed_text: String::new(),
        completed_text: None,
        emitted: false,
    });
    Ok(outputs
        .last_mut()
        .expect("the accumulated output was just added"))
}

fn un_emitted_text<'a>(
    outputs: &'a mut [AccumulatedText],
    key: &str,
) -> Result<&'a mut AccumulatedText, OpenAiError> {
    let output = outputs
        .iter_mut()
        .find(|output| output.key == key)
        .expect("the accumulated output should exist");
    if output.emitted {
        return Err(OpenAiError::InvalidResponse(format!(
            "OpenAI emitted semantic output {key} more than once"
        )));
    }
    Ok(output)
}

fn un_emitted_keys(outputs: &[AccumulatedText]) -> Vec<String> {
    outputs
        .iter()
        .filter(|output| !output.emitted)
        .map(|output| output.key.clone())
        .collect()
}

fn complete_text(
    payload: &Value,
    field: &str,
    output: &mut AccumulatedText,
) -> Result<(), OpenAiError> {
    if output.emitted {
        return Err(OpenAiError::InvalidResponse(format!(
            "OpenAI emitted semantic output {} more than once",
            output.key
        )));
    }
    output.completed_text = text_field(payload, field)?;
    Ok(())
}

fn append_delta(payload: &Value, output: &mut AccumulatedText) -> Result<(), OpenAiError> {
    if output.emitted {
        return Err(OpenAiError::InvalidResponse(format!(
            "OpenAI emitted a delta after completing semantic output {}",
            output.key
        )));
    }
    let delta = payload
        .get("delta")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            OpenAiError::InvalidResponse(
                "an OpenAI delta event did not contain a string delta".to_owned(),
            )
        })?;
    output.streamed_text.push_str(delta);
    Ok(())
}

fn text_field(payload: &Value, field: &str) -> Result<Option<String>, OpenAiError> {
    let Some(value) = payload.get(field) else {
        return Ok(None);
    };
    value
        .as_str()
        .map(|text| Some(text.to_owned()))
        .ok_or_else(|| {
            OpenAiError::InvalidResponse(format!(
                "an OpenAI completion event contained a non-string {field} field"
            ))
        })
}

fn preferred_text(streamed_text: &str, completed_text: &Option<String>) -> Option<String> {
    completed_text
        .clone()
        .or_else(|| (!streamed_text.is_empty()).then(|| streamed_text.to_owned()))
}

#[derive(Default)]
struct CompletedResponseContent {
    assistant_outputs: Vec<CompletedText>,
    function_calls: Vec<CompletedFunctionCall>,
}

struct CompletedText {
    key: String,
    text: String,
}

struct CompletedFunctionCall {
    key: String,
    call_id: Option<String>,
    name: Option<String>,
    arguments: String,
}

fn completed_response_content(payload: &Value) -> Result<CompletedResponseContent, OpenAiError> {
    let Some(output_value) = payload
        .get("response")
        .and_then(|response| response.get("output"))
    else {
        return Ok(CompletedResponseContent::default());
    };
    let output = output_value.as_array().ok_or_else(|| {
        OpenAiError::InvalidResponse(
            "the completed OpenAI response contained non-array output".to_owned(),
        )
    })?;
    let mut assistant_outputs = Vec::new();
    let mut function_calls = Vec::new();
    for (output_index, output_item) in output.iter().enumerate() {
        if output_item.get("type").and_then(Value::as_str) == Some("function_call") {
            let arguments = output_item
                .get("arguments")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    OpenAiError::InvalidResponse(
                        "completed OpenAI function call arguments were not a string".to_owned(),
                    )
                })?;
            function_calls.push(CompletedFunctionCall {
                key: format!("output_index={output_index}"),
                call_id: output_item
                    .get("call_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                name: output_item
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                arguments: arguments.to_owned(),
            });
            continue;
        }
        let Some(content_value) = output_item.get("content") else {
            continue;
        };
        let content = content_value.as_array().ok_or_else(|| {
            OpenAiError::InvalidResponse(
                "the completed OpenAI response contained non-array content".to_owned(),
            )
        })?;
        for (content_index, content_item) in content.iter().enumerate() {
            let key = format!("output_index={output_index};content_index={content_index}");
            if content_item.get("type").and_then(Value::as_str) == Some("output_text") {
                let content_text = content_item
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        OpenAiError::InvalidResponse(
                            "completed OpenAI output text was not a string".to_owned(),
                        )
                    })?;
                assistant_outputs.push(CompletedText {
                    key,
                    text: content_text.to_owned(),
                });
            }
        }
    }
    Ok(CompletedResponseContent {
        assistant_outputs,
        function_calls,
    })
}

fn completed_output_already_emitted(outputs: &[AccumulatedText], key: &str) -> bool {
    outputs
        .iter()
        .any(|output| output.emitted && (output.key == "default" || output.key == key))
}
#[cfg(test)]
mod tests;
