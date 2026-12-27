use std::collections::{HashMap, VecDeque};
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

type ResponseByteStream = BoxStream<'static, Result<Vec<u8>, OpenRouterCompletionsError>>;
type ProviderOutputStream =
    BoxStream<'static, Result<ModelDriverEvent, OpenRouterCompletionsError>>;

const PROVIDER_PAYLOAD_VERSION: u32 = 1;
const CONTENT_DELTA_EVENT_TYPE: &str = "content_delta";
const TOOL_CALL_ARGUMENTS_DELTA_EVENT_TYPE: &str = "tool_call_arguments_delta";

#[derive(Debug, Eq, PartialEq)]
pub enum OpenRouterCompletionsError {
    Authentication(String),
    RateLimited(String),
    Transport(String),
    InvalidRequest(String),
    InvalidResponse(String),
    StreamInterrupted(String),
    Provider(String),
}

impl Display for OpenRouterCompletionsError {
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

impl std::error::Error for OpenRouterCompletionsError {}

#[derive(Clone)]
enum ModelDriverEvent {
    AssistantResponse {
        content: String,
    },
    ModelSpecificEvent {
        event_type: String,
        payload: Value,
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

pub struct OpenRouterCompletionsModelDriver {
    http_client: Client,
    api_key: String,
    chat_completions_url: String,
    source: ModelSource,
}

impl OpenRouterCompletionsModelDriver {
    pub fn from_environment(model: ModelId) -> Result<Self, OpenRouterCompletionsError> {
        let api_key = std::env::var("OPENROUTER_API_KEY").map_err(|_| {
            OpenRouterCompletionsError::Authentication("OPENROUTER_API_KEY must be set".to_owned())
        })?;
        let base_url = std::env::var("TOG_OPENROUTER_BASE_URL")
            .unwrap_or_else(|_| "https://openrouter.ai/api/v1".to_owned());
        Ok(Self {
            http_client: Client::new(),
            api_key,
            chat_completions_url: format!("{}/chat/completions", base_url.trim_end_matches('/')),
            source: ModelSource::new(
                ProviderId::from_str("openrouter")
                    .expect("the OpenRouter provider identifier should be valid"),
                model,
            ),
        })
    }
}

impl ModelDriver for OpenRouterCompletionsModelDriver {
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
        let instructions = match input.instructions() {
            Ok(instructions) => instructions,
            Err(error) => return futures_util::future::ready(Err(error.into())).boxed(),
        };
        let messages = chat_messages(events, &instructions);
        request_body.insert("messages".to_owned(), messages);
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
        request_body.insert("stream".to_owned(), Value::Bool(true));

        let request = self
            .http_client
            .post(&self.chat_completions_url)
            .bearer_auth(&self.api_key)
            .json(&request_body)
            .build();
        let http_client = self.http_client.clone();
        async move {
            let request = match request {
                Ok(request) => request,
                Err(error) => {
                    let error = OpenRouterCompletionsError::InvalidRequest(error.to_string());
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
                        OpenRouterCompletionsError::Transport(error.to_string()),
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
                            OpenRouterCompletionsError::Transport(error.to_string()),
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
                        .map_err(|error| OpenRouterCompletionsError::Transport(error.to_string()))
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

fn chat_messages(events: &[ConversationEvent], instructions: &[&Instruction]) -> Value {
    let provider_call_ids = provider_tool_call_ids(events);
    let mut messages = Vec::<Value>::new();
    if let Some(rendered_instructions) = render_instructions(instructions) {
        messages.push(json!({
            "role": "system",
            "content": rendered_instructions,
        }));
    }
    let mut open_assistant: Option<(usize, ConversationEventId)> = None;
    for event in events {
        let content = match event.payload() {
            ConversationEventPayload::User(user) => {
                let text = user
                    .content()
                    .iter()
                    .map(|part| match part {
                        UserContent::Text(text) => text.as_str(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Some(json!({ "role": "user", "content": text }))
            }
            ConversationEventPayload::AssistantResponse(response) => {
                let message = json!({ "role": "assistant", "content": response.content() });
                open_assistant = Some((messages.len(), response.model_request_id()));
                Some(message)
            }
            ConversationEventPayload::ToolRequest(request) => {
                let call_id = provider_call_ids
                    .get(&event.id())
                    .cloned()
                    .unwrap_or_else(|| event.id().to_string());
                let tool_call = json!({
                    "id": call_id,
                    "type": "function",
                    "function": {
                        "name": request.tool_name().as_str(),
                        "arguments": serde_json::to_string(request.arguments())
                            .expect("the tool request arguments should serialize"),
                    }
                });
                match open_assistant {
                    Some((index, request_id)) if request_id == request.model_request_id() => {
                        let message = messages[index]
                            .as_object_mut()
                            .expect("the open assistant message should be an object");
                        if let Some(tool_calls) = message.get_mut("tool_calls") {
                            tool_calls
                                .as_array_mut()
                                .expect("the open tool calls should be an array")
                                .push(tool_call);
                        } else {
                            message.insert("tool_calls".to_owned(), Value::Array(vec![tool_call]));
                        }
                        None
                    }
                    _ => {
                        open_assistant = Some((messages.len(), request.model_request_id()));
                        Some(json!({
                            "role": "assistant",
                            "content": Value::Null,
                            "tool_calls": [tool_call],
                        }))
                    }
                }
            }
            ConversationEventPayload::ToolResponse(response) => {
                let call_id = provider_call_ids
                    .get(&response.tool_request_id())
                    .cloned()
                    .unwrap_or_else(|| response.tool_request_id().to_string());
                open_assistant = None;
                Some(json!({
                    "role": "tool",
                    "tool_call_id": call_id,
                    "content": serde_json::to_string(response.outcome())
                        .expect("the tool response outcome should serialize"),
                }))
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
        };
        if let Some(content) = content {
            messages.push(content);
        }
    }
    Value::Array(messages)
}

fn provider_tool(definition: &tog_tool::ToolDefinition) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": definition.name().as_str(),
            "description": definition.description().unwrap_or_default(),
            "parameters": provider_schema(definition.input_schema()),
        }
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
                provider_tool_call_id(request).map(|call_id| (event.id(), call_id))
            }
            _ => None,
        })
        .collect()
}

fn provider_tool_call_id(request: &ToolRequest) -> Option<String> {
    request
        .data()
        .and_then(|data| data.content().get("call_id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn classify_response_failure(
    status: StatusCode,
    body: String,
) -> Result<(), OpenRouterCompletionsError> {
    if status == StatusCode::BAD_REQUEST && is_context_limit_error(&body) {
        return Ok(());
    }

    Err(match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            OpenRouterCompletionsError::Authentication(body)
        }
        StatusCode::TOO_MANY_REQUESTS => OpenRouterCompletionsError::RateLimited(body),
        StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::UNPROCESSABLE_ENTITY => {
            OpenRouterCompletionsError::InvalidRequest(body)
        }
        _ => OpenRouterCompletionsError::Provider(format!(
            "OpenRouter chat completions returned {status}: {body}"
        )),
    })
}

fn is_context_limit_error(body: &str) -> bool {
    serde_json::from_str::<Value>(body)
        .ok()
        .is_some_and(|payload| is_context_limit_payload(&payload))
}

fn is_context_limit_payload(payload: &Value) -> bool {
    let error_text = payload
        .pointer("/error/code")
        .or_else(|| payload.pointer("/error/message"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    [
        "context_length",
        "context_window",
        "maximum context",
        "too many tokens",
    ]
    .into_iter()
    .any(|needle| error_text.contains(needle))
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
    error: OpenRouterCompletionsError,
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

fn provider_failure(
    error: &OpenRouterCompletionsError,
    failure_stage: FailureStage,
) -> (FailureCategory, String) {
    match error {
        OpenRouterCompletionsError::Authentication(_) => (
            FailureCategory::Authentication,
            "The model provider could not authenticate the invocation.".to_owned(),
        ),
        OpenRouterCompletionsError::RateLimited(_) => (
            FailureCategory::RateLimited,
            "The model provider rate-limited the invocation.".to_owned(),
        ),
        OpenRouterCompletionsError::Transport(_)
            if matches!(failure_stage, FailureStage::DuringStream) =>
        {
            (
                FailureCategory::StreamInterrupted,
                "The model response stream was interrupted.".to_owned(),
            )
        }
        OpenRouterCompletionsError::Transport(_) => (
            FailureCategory::Transport,
            "The model provider could not be reached.".to_owned(),
        ),
        OpenRouterCompletionsError::InvalidRequest(_) => (
            FailureCategory::InvalidRequest,
            "The model invocation request was invalid.".to_owned(),
        ),
        OpenRouterCompletionsError::InvalidResponse(_) => (
            FailureCategory::InvalidProviderResponse,
            "The model provider returned an invalid response.".to_owned(),
        ),
        OpenRouterCompletionsError::StreamInterrupted(_) => (
            FailureCategory::StreamInterrupted,
            "The model response stream was interrupted.".to_owned(),
        ),
        OpenRouterCompletionsError::Provider(_) => (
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

fn fail_stream(state: &mut ConversationEventStreamState, error: OpenRouterCompletionsError) {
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
) -> Result<(), OpenRouterCompletionsError> {
    let output = match driver_event {
        ModelDriverEvent::AssistantResponse { content } => ModelDriverOutput::AssistantResponse(
            AssistantResponse::new(model_request_id, content)
                .map_err(invalid_assistant_response)?,
        ),
        ModelDriverEvent::ModelSpecificEvent {
            event_type,
            payload,
            message,
        } => ModelDriverOutput::ModelSpecificEvent(
            ModelSpecificEvent::new_unpersisted(
                model_request_id,
                event_type,
                PROVIDER_PAYLOAD_VERSION,
                payload,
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
                .map_err(|error| OpenRouterCompletionsError::InvalidResponse(error.to_string()))?;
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

fn invalid_assistant_response(error: InvalidAssistantResponse) -> OpenRouterCompletionsError {
    OpenRouterCompletionsError::InvalidResponse(error.to_string())
}

fn invalid_model_specific_event(error: InvalidModelSpecificEvent) -> OpenRouterCompletionsError {
    OpenRouterCompletionsError::InvalidResponse(error.to_string())
}

fn invalid_tool_request(error: InvalidToolRequest) -> OpenRouterCompletionsError {
    OpenRouterCompletionsError::InvalidResponse(error.to_string())
}

fn invalid_model_response(error: InvalidModelResponse) -> OpenRouterCompletionsError {
    OpenRouterCompletionsError::InvalidResponse(error.to_string())
}

struct ServerSentEvent {
    data: String,
}

#[derive(Default)]
struct ServerSentEventDecoder {
    bytes: Vec<u8>,
    data_lines: Vec<String>,
    events: VecDeque<ServerSentEvent>,
}

impl ServerSentEventDecoder {
    fn push(&mut self, bytes: &[u8]) -> Result<(), OpenRouterCompletionsError> {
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

    fn finish(&mut self) -> Result<(), OpenRouterCompletionsError> {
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

    fn process_line(&mut self, line: Vec<u8>) -> Result<(), OpenRouterCompletionsError> {
        let line = String::from_utf8(line)
            .map_err(|error| OpenRouterCompletionsError::InvalidResponse(error.to_string()))?;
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
        if field == "data" {
            self.data_lines.push(value.to_owned());
        }
        Ok(())
    }

    fn dispatch_event(&mut self) {
        if !self.data_lines.is_empty() {
            self.events.push_back(ServerSentEvent {
                data: self.data_lines.join("\n"),
            });
            self.data_lines.clear();
        }
    }
}

struct AccumulatedToolCall {
    index: usize,
    call_id: Option<String>,
    name: Option<String>,
    arguments: String,
}

struct OpenRouterStreamState {
    response_bytes: ResponseByteStream,
    decoder: ServerSentEventDecoder,
    assistant_outputs: String,
    tool_calls: Vec<AccumulatedToolCall>,
    usage: Option<Usage>,
    finish_reason: Option<String>,
    pending_terminal: Option<(ModelOutcome, ModelContinuation)>,
    model_outputs: VecDeque<ModelDriverEvent>,
    stream_end: Option<ResponseEnd>,
    terminated: bool,
}

#[derive(Clone, Copy)]
enum ResponseEnd {
    BodyEnded,
    DoneSentinel,
}

fn model_output_stream(response_bytes: ResponseByteStream) -> ProviderOutputStream {
    let state = OpenRouterStreamState {
        response_bytes,
        decoder: ServerSentEventDecoder::default(),
        assistant_outputs: String::new(),
        tool_calls: Vec::new(),
        usage: None,
        finish_reason: None,
        pending_terminal: None,
        model_outputs: VecDeque::new(),
        stream_end: None,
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
                match process_server_sent_event(server_sent_event, &mut state) {
                    Ok(ProcessEventResult::Outputs(model_outputs)) => {
                        state.model_outputs.extend(model_outputs);
                    }
                    Ok(ProcessEventResult::Done) => {
                        state.decoder.events.clear();
                        state.stream_end = Some(ResponseEnd::DoneSentinel);
                    }
                    Err(error) => {
                        state.terminated = true;
                        return Some((Err(error), state));
                    }
                }
                continue;
            }
            if let Some(stream_end) = state.stream_end {
                if let Some((outcome, continuation)) = state.pending_terminal.take() {
                    state.model_outputs.push_back(ModelDriverEvent::Terminal {
                        outcome,
                        continuation,
                        usage: state.usage.take(),
                    });
                    state.terminated = true;
                    continue;
                }
                state.terminated = true;
                if state.finish_reason.is_some() {
                    return None;
                }
                let error = match stream_end {
                    ResponseEnd::BodyEnded => OpenRouterCompletionsError::StreamInterrupted(
                        "the response body ended before a finish_reason".to_owned(),
                    ),
                    ResponseEnd::DoneSentinel => OpenRouterCompletionsError::InvalidResponse(
                        "the stream ended before a finish_reason".to_owned(),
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
                    state.stream_end = Some(ResponseEnd::BodyEnded);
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

fn process_server_sent_event(
    server_sent_event: ServerSentEvent,
    state: &mut OpenRouterStreamState,
) -> Result<ProcessEventResult, OpenRouterCompletionsError> {
    if server_sent_event.data == "[DONE]" {
        return Ok(ProcessEventResult::Done);
    }

    let payload: Value = serde_json::from_str(&server_sent_event.data)
        .map_err(|error| OpenRouterCompletionsError::InvalidResponse(error.to_string()))?;
    if let Some(error) = payload.get("error") {
        return Err(OpenRouterCompletionsError::Provider(format!(
            "OpenRouter stream emitted an error: {error}"
        )));
    }

    state.usage = parsed_usage(&payload).or(state.usage.take());
    if state.finish_reason.is_some() {
        if payload_has_model_deltas(&payload) {
            return Err(OpenRouterCompletionsError::InvalidResponse(
                "OpenRouter emitted a model delta after the response completed".to_owned(),
            ));
        }
        return Ok(ProcessEventResult::Outputs(Vec::new()));
    }
    let finish_reason = parse_choice_deltas(&payload, state)?;
    let Some(finish_reason) = finish_reason else {
        return Ok(ProcessEventResult::Outputs(Vec::new()));
    };
    let model_events = finalize_response(state, &finish_reason)?;
    state.finish_reason = Some(finish_reason);
    Ok(ProcessEventResult::Outputs(model_events))
}

fn payload_has_model_deltas(payload: &Value) -> bool {
    let Some(choices) = payload.get("choices").and_then(Value::as_array) else {
        return false;
    };
    choices.iter().any(|choice| {
        choice
            .get("delta")
            .and_then(|delta| delta.get("content"))
            .and_then(Value::as_str)
            .is_some_and(|content| !content.is_empty())
            || choice
                .get("delta")
                .and_then(|delta| delta.get("tool_calls"))
                .is_some()
    })
}

fn parse_choice_deltas(
    payload: &Value,
    state: &mut OpenRouterStreamState,
) -> Result<Option<String>, OpenRouterCompletionsError> {
    let Some(choices) = payload.get("choices").and_then(Value::as_array) else {
        return Ok(None);
    };
    let Some(choice) = choices.first() else {
        return Ok(None);
    };
    if let Some(delta) = choice.get("delta") {
        if let Some(content) = delta.get("content") {
            match content {
                Value::String(content) => {
                    if !content.is_empty() {
                        state
                            .model_outputs
                            .push_back(ModelDriverEvent::ModelSpecificEvent {
                                event_type: CONTENT_DELTA_EVENT_TYPE.to_owned(),
                                payload: json!({}),
                                message: Some(content.clone()),
                            });
                    }
                    state.assistant_outputs.push_str(content);
                }
                Value::Null => {}
                _ => {
                    return Err(OpenRouterCompletionsError::InvalidResponse(
                        "an OpenRouter content delta was not a string".to_owned(),
                    ));
                }
            }
        }
        if let Some(tool_calls) = delta.get("tool_calls") {
            for tool_call in tool_calls
                .as_array()
                .ok_or_else(|| {
                    OpenRouterCompletionsError::InvalidResponse(
                        "an OpenRouter tool_calls delta was not an array".to_owned(),
                    )
                })?
                .iter()
            {
                accumulate_tool_call(tool_call, &mut state.tool_calls, &mut state.model_outputs)?;
            }
        }
    }
    Ok(choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .filter(|reason| !reason.is_empty())
        .map(str::to_owned))
}

fn accumulate_tool_call(
    tool_call: &Value,
    tool_calls: &mut Vec<AccumulatedToolCall>,
    model_outputs: &mut VecDeque<ModelDriverEvent>,
) -> Result<(), OpenRouterCompletionsError> {
    let index = tool_call
        .get("index")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            OpenRouterCompletionsError::InvalidResponse(
                "an OpenRouter tool_calls delta did not contain an integer index".to_owned(),
            )
        })? as usize;
    let call_id = tool_call
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let name = tool_call
        .get("function")
        .and_then(|function| function.get("name"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let arguments = tool_call
        .get("function")
        .and_then(|function| function.get("arguments"))
        .and_then(Value::as_str)
        .unwrap_or_default();

    if let Some(existing) = tool_calls.iter_mut().find(|call| call.index == index) {
        if existing.call_id.is_none() {
            existing.call_id = call_id;
        }
        if existing.name.is_none() {
            existing.name = name;
        }
        existing.arguments.push_str(arguments);
    } else {
        tool_calls.push(AccumulatedToolCall {
            index,
            call_id,
            name,
            arguments: arguments.to_owned(),
        });
    }

    if !arguments.is_empty() {
        let correlation_payload = tool_calls
            .iter()
            .find(|call| call.index == index)
            .and_then(|call| call.call_id.clone())
            .map(|call_id| json!({ "call_id": call_id }))
            .unwrap_or_else(|| json!({}));
        model_outputs.push_back(ModelDriverEvent::ModelSpecificEvent {
            event_type: TOOL_CALL_ARGUMENTS_DELTA_EVENT_TYPE.to_owned(),
            payload: correlation_payload,
            message: Some(arguments.to_owned()),
        });
    }

    Ok(())
}

fn parsed_usage(payload: &Value) -> Option<Usage> {
    let usage = payload.get("usage")?;
    let input_tokens = usage.get("prompt_tokens")?.as_u64()?;
    let output_tokens = usage.get("completion_tokens")?.as_u64()?;
    Some(Usage::new(input_tokens, output_tokens))
}

fn finalize_response(
    state: &mut OpenRouterStreamState,
    finish_reason: &str,
) -> Result<Vec<ModelDriverEvent>, OpenRouterCompletionsError> {
    let mut model_events = Vec::new();
    let continuation = match finish_reason {
        "stop" => {
            let content = std::mem::take(&mut state.assistant_outputs);
            if !content.trim().is_empty() {
                model_events.push(ModelDriverEvent::AssistantResponse { content });
            }
            ModelContinuation::Complete
        }
        "tool_calls" => {
            let content = std::mem::take(&mut state.assistant_outputs);
            if !content.trim().is_empty() {
                model_events.push(ModelDriverEvent::AssistantResponse { content });
            }
            let tool_calls = std::mem::take(&mut state.tool_calls);
            if tool_calls.is_empty() {
                return Err(OpenRouterCompletionsError::InvalidResponse(
                    "the response finished with tool_calls but contained no tool calls".to_owned(),
                ));
            }
            for mut tool_call in tool_calls {
                let name = tool_call.name.take().ok_or_else(|| {
                    OpenRouterCompletionsError::InvalidResponse(
                        "a completed tool call did not contain a name".to_owned(),
                    )
                })?;
                let arguments = parse_function_call_arguments(&tool_call.arguments)?;
                model_events.push(ModelDriverEvent::ToolRequest {
                    tool_name: ToolName::try_new(name).map_err(|error| {
                        OpenRouterCompletionsError::InvalidResponse(error.to_string())
                    })?,
                    arguments,
                    provider_call_id: tool_call.call_id,
                });
            }
            ModelContinuation::Continue
        }
        "length" => {
            state.pending_terminal = Some((
                failed_outcome(
                    FailureCategory::ProviderFailure,
                    "The model response was cut off before completing.",
                ),
                ModelContinuation::Complete,
            ));
            return Ok(model_events);
        }
        "content_filter" => {
            state.pending_terminal = Some((
                failed_outcome(
                    FailureCategory::Refusal,
                    "The model response was filtered by the provider.",
                ),
                ModelContinuation::Complete,
            ));
            return Ok(model_events);
        }
        other => {
            return Err(OpenRouterCompletionsError::InvalidResponse(format!(
                "OpenRouter stream finished with the unsupported finish_reason {other}"
            )));
        }
    };

    let has_model_output = model_events.iter().any(|event| {
        matches!(
            event,
            ModelDriverEvent::AssistantResponse { .. } | ModelDriverEvent::ToolRequest { .. }
        )
    });
    if !has_model_output {
        return Err(OpenRouterCompletionsError::InvalidResponse(
            "the completed OpenRouter response contained no model message".to_owned(),
        ));
    }
    state.pending_terminal = Some((ModelOutcome::Succeeded, continuation));
    Ok(model_events)
}

fn parse_function_call_arguments(arguments: &str) -> Result<Value, OpenRouterCompletionsError> {
    if arguments.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_str(arguments).map_err(|error| {
        OpenRouterCompletionsError::InvalidResponse(format!(
            "a tool call contained invalid JSON arguments: {error}"
        ))
    })
}

#[cfg(test)]
mod tests;
