use std::collections::VecDeque;

use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use serde_json::{Map, Value, json};

use super::usage::parsed_usage;
use super::{
    FailureStage, GeminiInteractionsError, PROVIDER_PAYLOAD_VERSION, THOUGHT_EVENT_TYPE,
    failed_outcome, is_context_limit_payload, provider_failure,
};
use crate::sse::{ServerSentEvent, ServerSentEventDecoder, SseError};
use tog::conversation::{
    AssistantResponse, ConversationEventId, FailureCategory, InvalidAssistantResponse,
    InvalidModelResponse, InvalidModelSpecificEvent, InvalidToolRequest, ModelContinuation,
    ModelData, ModelOutcome, ModelResponse, ModelSpecificEvent, ToolName, ToolRequest, Usage,
};
use tog::model_driver::{ModelDriverOutput, ModelDriverOutputBatch, ModelOutputStream};

type ResponseByteStream = BoxStream<'static, Result<Vec<u8>, GeminiInteractionsError>>;

const DONE_SENTINEL: &str = "[DONE]";
const CONTENT_DELTA_EVENT_TYPE: &str = "content_delta";
const THOUGHT_SUMMARY_DELTA_EVENT_TYPE: &str = "thought_summary_delta";
const TOOL_CALL_ARGUMENTS_DELTA_EVENT_TYPE: &str = "tool_call_arguments_delta";

pub(crate) fn model_output_stream(
    response_bytes: ResponseByteStream,
    model_request_id: ConversationEventId,
) -> ModelOutputStream {
    let state = GeminiInteractionsStreamState {
        response_bytes,
        decoder: ServerSentEventDecoder::default(),
        interpreter: StreamInterpreterState::default(),
        pending_batches: VecDeque::new(),
        response_end: None,
        terminated: false,
    };

    stream::unfold(state, move |mut state| async move {
        loop {
            if let Some(batch) = state.pending_batches.pop_front() {
                return Some((Ok(batch), state));
            }
            if state.terminated {
                return None;
            }
            if let Some(server_sent_event) = state.decoder.next() {
                match process_event(server_sent_event, model_request_id, &mut state.interpreter) {
                    Ok(ProcessEventResult::Batches(batches)) => {
                        if state.interpreter.completed {
                            state.terminated = true;
                        }
                        state.pending_batches.extend(batches);
                    }
                    Ok(ProcessEventResult::Done) => {
                        state.decoder.clear();
                        state.response_end = Some(ResponseEnd::DoneSentinel);
                    }
                    Err(error) => {
                        state.terminated = true;
                        state
                            .pending_batches
                            .push_back(failed_terminal_batch(model_request_id, &error));
                    }
                }
                continue;
            }
            if let Some(response_end) = state.response_end {
                state.terminated = true;
                if state.interpreter.completed {
                    return None;
                }
                let error = match response_end {
                    ResponseEnd::BodyEnded => GeminiInteractionsError::StreamInterrupted(
                        "the response body ended before a terminal interaction event".to_owned(),
                    ),
                    ResponseEnd::DoneSentinel => GeminiInteractionsError::InvalidResponse(
                        "the stream ended before a terminal interaction event".to_owned(),
                    ),
                };
                state
                    .pending_batches
                    .push_back(failed_terminal_batch(model_request_id, &error));
                continue;
            }

            match state.response_bytes.next().await {
                Some(Ok(bytes)) => {
                    if let Err(error) = state.decoder.push(&bytes) {
                        state.terminated = true;
                        state.pending_batches.push_back(failed_terminal_batch(
                            model_request_id,
                            &invalid_sse(error),
                        ));
                    }
                }
                Some(Err(error)) => {
                    state.terminated = true;
                    state
                        .pending_batches
                        .push_back(failed_terminal_batch(model_request_id, &error));
                }
                None => {
                    if let Err(error) = state.decoder.finish() {
                        state.terminated = true;
                        state.pending_batches.push_back(failed_terminal_batch(
                            model_request_id,
                            &invalid_sse(error),
                        ));
                    }
                    state.response_end = Some(ResponseEnd::BodyEnded);
                }
            }
        }
    })
    .boxed()
}

pub(crate) fn context_limit_stream(model_request_id: ConversationEventId) -> ModelOutputStream {
    terminal_only_stream(
        model_request_id,
        failed_outcome(
            FailureCategory::ContextLimitExceeded,
            "The model context limit was exceeded.",
        ),
        ModelContinuation::Complete,
        None,
    )
}

pub(crate) fn failed_terminal_stream(
    model_request_id: ConversationEventId,
    failure_stage: FailureStage,
    error: GeminiInteractionsError,
) -> ModelOutputStream {
    let (category, message) = provider_failure(&error, failure_stage);
    terminal_only_stream(
        model_request_id,
        failed_outcome(category, &message),
        ModelContinuation::Complete,
        None,
    )
}

fn terminal_only_stream(
    model_request_id: ConversationEventId,
    outcome: ModelOutcome,
    continuation: ModelContinuation,
    usage: Option<Usage>,
) -> ModelOutputStream {
    let response = terminal_model_response(model_request_id, outcome, continuation, usage)
        .expect("the terminal model response should be valid");
    stream::once(async move {
        Ok(ModelDriverOutputBatch::from(
            ModelDriverOutput::ModelResponse(response),
        ))
    })
    .boxed()
}

fn failed_terminal_batch(
    model_request_id: ConversationEventId,
    error: &GeminiInteractionsError,
) -> ModelDriverOutputBatch {
    let (category, message) = provider_failure(error, FailureStage::DuringStream);
    let response = terminal_model_response(
        model_request_id,
        failed_outcome(category, &message),
        ModelContinuation::Complete,
        None,
    )
    .expect("the failed terminal model response should be valid");
    ModelDriverOutputBatch::from(ModelDriverOutput::ModelResponse(response))
}

fn terminal_model_response(
    model_request_id: ConversationEventId,
    outcome: ModelOutcome,
    continuation: ModelContinuation,
    usage: Option<Usage>,
) -> Result<ModelResponse, InvalidModelResponse> {
    ModelResponse::new(model_request_id, Vec::new(), outcome, continuation, usage)
}

fn invalid_assistant_response(error: InvalidAssistantResponse) -> GeminiInteractionsError {
    GeminiInteractionsError::InvalidResponse(error.to_string())
}

fn invalid_model_specific_event(error: InvalidModelSpecificEvent) -> GeminiInteractionsError {
    GeminiInteractionsError::InvalidResponse(error.to_string())
}

fn invalid_tool_request(error: InvalidToolRequest) -> GeminiInteractionsError {
    GeminiInteractionsError::InvalidResponse(error.to_string())
}

fn invalid_model_response(error: InvalidModelResponse) -> GeminiInteractionsError {
    GeminiInteractionsError::InvalidResponse(error.to_string())
}

fn invalid_sse(error: SseError) -> GeminiInteractionsError {
    GeminiInteractionsError::InvalidResponse(error.to_string())
}

struct GeminiInteractionsStreamState {
    response_bytes: ResponseByteStream,
    decoder: ServerSentEventDecoder,
    interpreter: StreamInterpreterState,
    pending_batches: VecDeque<ModelDriverOutputBatch>,
    response_end: Option<ResponseEnd>,
    terminated: bool,
}

#[derive(Clone, Copy)]
enum ResponseEnd {
    BodyEnded,
    DoneSentinel,
}

enum ProcessEventResult {
    Batches(Vec<ModelDriverOutputBatch>),
    Done,
}

#[derive(Default)]
struct StreamInterpreterState {
    current_step: Option<CurrentStep>,
    held_outputs: Vec<ModelDriverOutput>,
    completed: bool,
}

enum CurrentStep {
    ModelOutput {
        text: String,
    },
    Thought {
        signature: Option<String>,
        summary: Vec<Value>,
    },
    FunctionCall {
        id: String,
        name: String,
        arguments_json: String,
        initial_arguments: Option<Value>,
    },
    Other,
}

fn process_event(
    server_sent_event: ServerSentEvent,
    model_request_id: ConversationEventId,
    state: &mut StreamInterpreterState,
) -> Result<ProcessEventResult, GeminiInteractionsError> {
    if server_sent_event.data == DONE_SENTINEL {
        return Ok(ProcessEventResult::Done);
    }

    let payload: Value = serde_json::from_str(&server_sent_event.data)
        .map_err(|error| GeminiInteractionsError::InvalidResponse(error.to_string()))?;
    let event_type = resolve_event_type(&payload, server_sent_event.name)?;

    let batches = match event_type.as_str() {
        "interaction.created" | "interaction.status_update" => Vec::new(),
        "step.start" => start_step(&payload, state)?,
        "step.delta" => delta_step(model_request_id, &payload, state)?,
        "step.stop" => stop_step(model_request_id, state)?,
        "interaction.completed" => complete_interaction(model_request_id, &payload, state)?,
        "error" => failed_completion(model_request_id, &payload, state)?,
        _ => Vec::new(),
    };
    Ok(ProcessEventResult::Batches(batches))
}

fn resolve_event_type(
    payload: &Value,
    server_sent_event_name: Option<String>,
) -> Result<String, GeminiInteractionsError> {
    let payload_event_type = match payload.get("event_type") {
        Some(Value::String(event_type)) => Some(event_type.clone()),
        Some(_) => {
            return Err(GeminiInteractionsError::InvalidResponse(
                "a Gemini stream event contained a non-string event_type".to_owned(),
            ));
        }
        None => None,
    };
    if let (Some(payload_event_type), Some(server_sent_event_name)) =
        (&payload_event_type, &server_sent_event_name)
        && payload_event_type != server_sent_event_name
    {
        return Err(GeminiInteractionsError::InvalidResponse(format!(
            "Gemini stream event {server_sent_event_name} did not match payload event_type {payload_event_type}"
        )));
    }
    Ok(payload_event_type
        .or(server_sent_event_name)
        .unwrap_or_else(|| "unknown".to_owned()))
}

fn one_batch_per_output(outputs: Vec<ModelDriverOutput>) -> Vec<ModelDriverOutputBatch> {
    outputs
        .into_iter()
        .map(ModelDriverOutputBatch::from)
        .collect()
}

fn progress_output(
    model_request_id: ConversationEventId,
    event_type: &str,
    payload: Value,
    message: Option<String>,
) -> Result<ModelDriverOutput, GeminiInteractionsError> {
    Ok(ModelDriverOutput::ModelSpecificEvent(
        ModelSpecificEvent::new_unpersisted(
            model_request_id,
            event_type.to_owned(),
            PROVIDER_PAYLOAD_VERSION,
            payload,
            message,
        )
        .map_err(invalid_model_specific_event)?,
    ))
}

fn start_step(
    payload: &Value,
    state: &mut StreamInterpreterState,
) -> Result<Vec<ModelDriverOutputBatch>, GeminiInteractionsError> {
    let step = payload.get("step").ok_or_else(|| {
        GeminiInteractionsError::InvalidResponse(
            "a step.start event did not contain a step object".to_owned(),
        )
    })?;
    state.current_step = match step.get("type").and_then(Value::as_str) {
        Some("model_output") => Some(CurrentStep::ModelOutput {
            text: String::new(),
        }),
        Some("thought") => Some(CurrentStep::Thought {
            signature: None,
            summary: Vec::new(),
        }),
        Some("function_call") => {
            let id = step.get("id").and_then(Value::as_str).ok_or_else(|| {
                GeminiInteractionsError::InvalidResponse(
                    "a function call step did not contain an id".to_owned(),
                )
            })?;
            let name = step.get("name").and_then(Value::as_str).ok_or_else(|| {
                GeminiInteractionsError::InvalidResponse(
                    "a function call step did not contain a name".to_owned(),
                )
            })?;
            let initial_arguments = step
                .get("arguments")
                .filter(|arguments| arguments.is_object())
                .filter(|arguments| {
                    !arguments
                        .as_object()
                        .is_some_and(|arguments| arguments.is_empty())
                })
                .cloned();
            Some(CurrentStep::FunctionCall {
                id: id.to_owned(),
                name: name.to_owned(),
                arguments_json: String::new(),
                initial_arguments,
            })
        }
        _ => Some(CurrentStep::Other),
    };
    Ok(Vec::new())
}

fn delta_step(
    model_request_id: ConversationEventId,
    payload: &Value,
    state: &mut StreamInterpreterState,
) -> Result<Vec<ModelDriverOutputBatch>, GeminiInteractionsError> {
    let Some(current_step) = state.current_step.as_mut() else {
        return Ok(Vec::new());
    };
    let delta = payload.get("delta").ok_or_else(|| {
        GeminiInteractionsError::InvalidResponse(
            "a step.delta event did not contain a delta object".to_owned(),
        )
    })?;
    match (current_step, delta.get("type").and_then(Value::as_str)) {
        (CurrentStep::ModelOutput { text }, Some("text")) => {
            let delta_text = delta
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            text.push_str(delta_text);
            if delta_text.is_empty() {
                return Ok(Vec::new());
            }
            Ok(one_batch_per_output(vec![progress_output(
                model_request_id,
                CONTENT_DELTA_EVENT_TYPE,
                json!({}),
                Some(delta_text.to_owned()),
            )?]))
        }
        (CurrentStep::Thought { signature, .. }, Some("thought_signature")) => {
            if let Some(value) = delta
                .get("signature")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
            {
                *signature = Some(value.to_owned());
            }
            Ok(Vec::new())
        }
        (CurrentStep::Thought { summary, .. }, Some("thought_summary")) => {
            let Some(summary_text) = delta.pointer("/content/text").and_then(Value::as_str) else {
                return Ok(Vec::new());
            };
            summary.push(json!({ "type": "text", "text": summary_text }));
            Ok(one_batch_per_output(vec![progress_output(
                model_request_id,
                THOUGHT_SUMMARY_DELTA_EVENT_TYPE,
                json!({}),
                Some(summary_text.to_owned()),
            )?]))
        }
        (CurrentStep::FunctionCall { arguments_json, .. }, Some("arguments_delta")) => {
            let arguments = delta
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or_default();
            arguments_json.push_str(arguments);
            if arguments.is_empty() {
                return Ok(Vec::new());
            }
            Ok(one_batch_per_output(vec![progress_output(
                model_request_id,
                TOOL_CALL_ARGUMENTS_DELTA_EVENT_TYPE,
                json!({}),
                Some(arguments.to_owned()),
            )?]))
        }
        _ => Ok(Vec::new()),
    }
}

fn stop_step(
    model_request_id: ConversationEventId,
    state: &mut StreamInterpreterState,
) -> Result<Vec<ModelDriverOutputBatch>, GeminiInteractionsError> {
    let Some(current_step) = state.current_step.take() else {
        return Ok(Vec::new());
    };
    match current_step {
        CurrentStep::ModelOutput { text } => {
            if !text.trim().is_empty() {
                state
                    .held_outputs
                    .push(assistant_response_output(model_request_id, text)?);
            }
        }
        CurrentStep::Thought { signature, summary } => {
            if let Some(output) = thought_output(model_request_id, signature, summary)? {
                state.held_outputs.push(output);
            }
        }
        CurrentStep::FunctionCall {
            id,
            name,
            arguments_json,
            initial_arguments,
        } => {
            state.held_outputs.push(tool_request_output(
                model_request_id,
                id,
                name,
                arguments_json,
                initial_arguments,
            )?);
        }
        CurrentStep::Other => {}
    }
    Ok(Vec::new())
}

fn complete_interaction(
    model_request_id: ConversationEventId,
    payload: &Value,
    state: &mut StreamInterpreterState,
) -> Result<Vec<ModelDriverOutputBatch>, GeminiInteractionsError> {
    state.completed = true;
    let status = payload
        .pointer("/interaction/status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let (outcome, continuation) = match status {
        "completed" => (ModelOutcome::Succeeded, ModelContinuation::Complete),
        "requires_action" => (ModelOutcome::Succeeded, ModelContinuation::Continue),
        "incomplete" => (
            failed_outcome(
                FailureCategory::ProviderFailure,
                "The model output was cut off before completing.",
            ),
            ModelContinuation::Complete,
        ),
        "failed" => (
            failed_outcome(
                FailureCategory::ProviderFailure,
                "The model provider failed the invocation.",
            ),
            ModelContinuation::Complete,
        ),
        _ => (
            failed_outcome(
                FailureCategory::ProviderFailure,
                "The model provider ended the interaction before completing it.",
            ),
            ModelContinuation::Complete,
        ),
    };
    let succeeded = matches!(status, "completed" | "requires_action");
    let usage = parsed_usage(payload);
    let outputs = std::mem::take(&mut state.held_outputs);
    let mut batches = Vec::new();
    if succeeded && !outputs.is_empty() {
        batches.push(ModelDriverOutputBatch::try_new(outputs).map_err(|_| {
            GeminiInteractionsError::InvalidResponse(
                "the completed interaction contained no model message".to_owned(),
            )
        })?);
    }
    let terminal = ModelDriverOutput::ModelResponse(
        terminal_model_response(model_request_id, outcome, continuation, usage)
            .map_err(invalid_model_response)?,
    );
    batches.push(ModelDriverOutputBatch::from(terminal));
    Ok(batches)
}

fn failed_completion(
    model_request_id: ConversationEventId,
    payload: &Value,
    state: &mut StreamInterpreterState,
) -> Result<Vec<ModelDriverOutputBatch>, GeminiInteractionsError> {
    state.completed = true;
    let (category, message) = stream_error_failure(payload);
    let batch = category_terminal_batch(model_request_id, category, message);
    Ok(vec![batch])
}

fn category_terminal_batch(
    model_request_id: ConversationEventId,
    category: FailureCategory,
    message: &str,
) -> ModelDriverOutputBatch {
    let response = terminal_model_response(
        model_request_id,
        failed_outcome(category, message),
        ModelContinuation::Complete,
        None,
    )
    .expect("the failed terminal model response should be valid");
    ModelDriverOutputBatch::from(ModelDriverOutput::ModelResponse(response))
}

fn stream_error_failure(payload: &Value) -> (FailureCategory, &'static str) {
    if is_context_limit_payload(payload) {
        return (
            FailureCategory::ContextLimitExceeded,
            "The model context limit was exceeded.",
        );
    }
    let error_code = payload
        .pointer("/error/code")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if error_code.contains("quota") || error_code.contains("rate") {
        (
            FailureCategory::RateLimited,
            "The model provider rate-limited the invocation.",
        )
    } else if error_code.contains("permission")
        || error_code.contains("unauthorized")
        || error_code.contains("forbidden")
    {
        (
            FailureCategory::Authentication,
            "The model provider could not authenticate the invocation.",
        )
    } else {
        (
            FailureCategory::ProviderFailure,
            "The model provider failed the invocation.",
        )
    }
}

fn assistant_response_output(
    model_request_id: ConversationEventId,
    content: String,
) -> Result<ModelDriverOutput, GeminiInteractionsError> {
    Ok(ModelDriverOutput::AssistantResponse(
        AssistantResponse::new(model_request_id, content).map_err(invalid_assistant_response)?,
    ))
}

fn thought_output(
    model_request_id: ConversationEventId,
    signature: Option<String>,
    summary: Vec<Value>,
) -> Result<Option<ModelDriverOutput>, GeminiInteractionsError> {
    if signature.is_none() && summary.is_empty() {
        return Ok(None);
    }
    let mut payload = Map::new();
    if let Some(signature) = signature {
        payload.insert("signature".to_owned(), Value::String(signature));
    }
    if !summary.is_empty() {
        payload.insert("summary".to_owned(), Value::Array(summary.clone()));
    }
    let message = joined_summary_texts(&summary);
    Ok(Some(ModelDriverOutput::ModelSpecificEvent(
        ModelSpecificEvent::new(
            model_request_id,
            THOUGHT_EVENT_TYPE.to_owned(),
            PROVIDER_PAYLOAD_VERSION,
            Value::Object(payload),
            message,
        )
        .map_err(invalid_model_specific_event)?,
    )))
}

fn tool_request_output(
    model_request_id: ConversationEventId,
    id: String,
    name: String,
    arguments_json: String,
    initial_arguments: Option<Value>,
) -> Result<ModelDriverOutput, GeminiInteractionsError> {
    let arguments = if arguments_json.trim().is_empty() {
        initial_arguments.unwrap_or_else(|| Value::Object(Map::new()))
    } else {
        parse_arguments(&arguments_json)?
    };
    let data = ModelData::new(Map::from_iter([(
        "call_id".to_owned(),
        Value::String(id.clone()),
    )]))
    .map_err(|error| GeminiInteractionsError::InvalidResponse(error.to_string()))?;
    Ok(ModelDriverOutput::ToolRequest(
        ToolRequest::try_new(
            model_request_id,
            ToolName::try_new(name)
                .map_err(|error| GeminiInteractionsError::InvalidResponse(error.to_string()))?,
            arguments,
            Some(data),
        )
        .map_err(invalid_tool_request)?,
    ))
}

fn parse_arguments(arguments: &str) -> Result<Value, GeminiInteractionsError> {
    if arguments.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_str(arguments).map_err(|error| {
        GeminiInteractionsError::InvalidResponse(format!(
            "a function call contained invalid JSON arguments: {error}"
        ))
    })
}

fn joined_summary_texts(summary: &[Value]) -> Option<String> {
    let message = summary
        .iter()
        .filter_map(|value| value.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    (!message.is_empty()).then_some(message)
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt;
    use serde_json::json;

    use super::{
        ConversationEventId, GeminiInteractionsError, ModelDriverOutput, ModelDriverOutputBatch,
        ProcessEventResult, ResponseByteStream, StreamInterpreterState, model_output_stream,
        process_event, resolve_event_type,
    };
    use crate::sse::ServerSentEvent;
    use tog::conversation::{
        AssistantResponse, ConversationEventPersistence, FailureCategory, ModelContinuation,
        ModelOutcome, ModelResponse, ToolRequest,
    };

    fn response_byte_stream(chunks: Vec<Vec<u8>>) -> ResponseByteStream {
        futures_util::stream::iter(
            chunks
                .into_iter()
                .map(Ok::<Vec<u8>, GeminiInteractionsError>),
        )
        .boxed()
    }

    fn event(input: &str) -> ServerSentEvent {
        ServerSentEvent {
            name: None,
            data: input.to_owned(),
        }
    }

    fn batched_outputs(batches: Vec<ModelDriverOutputBatch>) -> Vec<ModelDriverOutput> {
        batches
            .into_iter()
            .flat_map(|batch| batch.into_outputs())
            .collect()
    }

    async fn collect_stream(input: &str) -> Vec<ModelDriverOutput> {
        let mut stream = model_output_stream(
            response_byte_stream(vec![input.as_bytes().to_vec()]),
            ConversationEventId::new(),
        );
        let mut outputs = Vec::new();
        while let Some(batch) = stream.next().await {
            outputs.extend(batch.expect("the batch should be valid").into_outputs());
        }
        outputs
    }

    fn assistant(output: &ModelDriverOutput) -> Option<&AssistantResponse> {
        match output {
            ModelDriverOutput::AssistantResponse(response) => Some(response),
            _ => None,
        }
    }

    fn specific(output: &ModelDriverOutput) -> Option<&tog::conversation::ModelSpecificEvent> {
        match output {
            ModelDriverOutput::ModelSpecificEvent(event) => Some(event),
            _ => None,
        }
    }

    fn tool_request(output: &ModelDriverOutput) -> Option<&ToolRequest> {
        match output {
            ModelDriverOutput::ToolRequest(request) => Some(request),
            _ => None,
        }
    }

    fn model_response(output: &ModelDriverOutput) -> Option<&ModelResponse> {
        match output {
            ModelDriverOutput::ModelResponse(response) => Some(response),
            _ => None,
        }
    }

    #[test]
    fn delta_events_emit_single_unpersisted_progress_batches() {
        let mut state = StreamInterpreterState::default();
        let results = process_event(
            event(
                "{\"index\":0,\"step\":{\"type\":\"model_output\"},\"event_type\":\"step.start\"}",
            ),
            ConversationEventId::new(),
            &mut state,
        )
        .expect("the step start should process");
        let ProcessEventResult::Batches(batches) = results else {
            panic!("the step start should not end the stream");
        };
        assert!(batches.is_empty());
        let results = process_event(
            event(
                "{\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"Hello\"},\"event_type\":\"step.delta\"}",
            ),
            ConversationEventId::new(),
            &mut state,
        )
        .expect("the delta should process");
        let ProcessEventResult::Batches(batches) = results else {
            panic!("the delta should not end the stream");
        };
        let outputs = batched_outputs(batches);
        assert_eq!(outputs.len(), 1);
        assert!(matches!(
            specific(&outputs[0]),
            Some(event) if event.provider_event_type() == "content_delta"
                && event.persistence() == ConversationEventPersistence::Unpersisted
                && event.message() == Some("Hello")
        ));
    }

    #[tokio::test]
    async fn text_deltas_stream_progress_then_the_completed_interaction_supplies_durable_outputs() {
        let input = concat!(
            "data: {\"index\":0,\"step\":{\"type\":\"model_output\"},\"event_type\":\"step.start\"}\n\n",
            "data: {\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"Hello \"},\"event_type\":\"step.delta\"}\n\n",
            "data: {\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"world\"},\"event_type\":\"step.delta\"}\n\n",
            "data: {\"index\":0,\"event_type\":\"step.stop\"}\n\n",
            "data: {\"interaction\":{\"id\":\"v1_1\",\"status\":\"completed\",\"usage\":{\"total_input_tokens\":10,\"total_output_tokens\":5,\"total_tokens\":15}},\"event_type\":\"interaction.completed\"}\n\n",
            "data: [DONE]\n\n"
        );

        let outputs = collect_stream(input).await;
        assert_eq!(outputs.len(), 4, "two deltas, answer, then terminal");
        for (position, expected_text) in [(0, "Hello "), (1, "world")] {
            assert!(matches!(
                specific(&outputs[position]),
                Some(event) if event.provider_event_type() == "content_delta"
                    && event.persistence() == ConversationEventPersistence::Unpersisted
                    && event.message() == Some(expected_text)
            ));
        }
        assert!(matches!(
            assistant(&outputs[2]),
            Some(response) if response.content() == "Hello world"
        ));
        let terminal = model_response(&outputs[3]).expect("the final output should be a terminal");
        assert!(matches!(terminal.outcome(), ModelOutcome::Succeeded));
        assert_eq!(terminal.continuation(), ModelContinuation::Complete);
        let usage = terminal.usage().expect("usage should be recorded");
        assert_eq!(usage.input_tokens(), Some(10));
        assert_eq!(usage.output_tokens(), Some(5));
        assert_eq!(usage.total_tokens(), Some(15));
    }

    #[tokio::test]
    async fn thought_and_function_call_steps_produce_durable_outputs_with_continuation() {
        let input = concat!(
            "data: {\"index\":0,\"step\":{\"type\":\"thought\"},\"event_type\":\"step.start\"}\n\n",
            "data: {\"index\":0,\"delta\":{\"type\":\"thought_summary\",\"content\":{\"type\":\"text\",\"text\":\"Thinking.\"}},\"event_type\":\"step.delta\"}\n\n",
            "data: {\"index\":0,\"delta\":{\"type\":\"thought_signature\",\"signature\":\"thought_sig\"},\"event_type\":\"step.delta\"}\n\n",
            "data: {\"index\":0,\"event_type\":\"step.stop\"}\n\n",
            "data: {\"index\":1,\"step\":{\"id\":\"call_1\",\"type\":\"function_call\",\"name\":\"shell\",\"arguments\":{}},\"event_type\":\"step.start\"}\n\n",
            "data: {\"index\":1,\"delta\":{\"type\":\"arguments_delta\",\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"},\"event_type\":\"step.delta\"}\n\n",
            "data: {\"index\":1,\"event_type\":\"step.stop\"}\n\n",
            "data: {\"interaction\":{\"id\":\"v1_2\",\"status\":\"requires_action\"},\"event_type\":\"interaction.completed\"}\n\n",
            "data: [DONE]\n\n"
        );

        let outputs = collect_stream(input).await;
        assert_eq!(
            outputs.len(),
            5,
            "thought progress, argument progress, durable thought, tool request, then terminal"
        );
        assert!(matches!(
            specific(&outputs[0]),
            Some(event) if event.provider_event_type() == "thought_summary_delta"
                && event.persistence() == ConversationEventPersistence::Unpersisted
                && event.message() == Some("Thinking.")
        ));
        assert!(matches!(
            specific(&outputs[1]),
            Some(event) if event.provider_event_type() == "tool_call_arguments_delta"
                && event.persistence() == ConversationEventPersistence::Unpersisted
                && event.message() == Some("{\"command\":\"pwd\"}")
        ));
        assert!(matches!(
            specific(&outputs[2]),
            Some(event) if event.provider_event_type() == "thought"
                && event.persistence() == ConversationEventPersistence::Durable
                && event.payload()["signature"] == "thought_sig"
                && event.payload()["summary"] == json!([{ "type": "text", "text": "Thinking." }])
                && event.message() == Some("Thinking.")
        ));
        assert!(matches!(
            tool_request(&outputs[3]),
            Some(request) if request.tool_name().as_str() == "shell"
                && request.arguments() == &json!({ "command": "pwd" })
                && request.data().and_then(|data| data.content().get("call_id")).and_then(serde_json::Value::as_str)
                    == Some("call_1")
        ));
        let terminal = model_response(&outputs[4]).expect("the terminal should be present");
        assert!(matches!(terminal.outcome(), ModelOutcome::Succeeded));
        assert_eq!(terminal.continuation(), ModelContinuation::Continue);
    }

    #[tokio::test]
    async fn a_failed_completed_interaction_drops_durable_outputs() {
        let input = concat!(
            "data: {\"index\":0,\"step\":{\"type\":\"model_output\"},\"event_type\":\"step.start\"}\n\n",
            "data: {\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"partial\"},\"event_type\":\"step.delta\"}\n\n",
            "data: {\"index\":0,\"event_type\":\"step.stop\"}\n\n",
            "data: {\"interaction\":{\"id\":\"v1_3\",\"status\":\"failed\"},\"event_type\":\"interaction.completed\"}\n\n",
            "data: [DONE]\n\n"
        );

        let outputs = collect_stream(input).await;
        assert_eq!(
            outputs.len(),
            2,
            "unpersisted progress then the failed terminal"
        );
        assert!(matches!(
            specific(&outputs[0]),
            Some(event) if event.persistence() == ConversationEventPersistence::Unpersisted
        ));
        let terminal = model_response(&outputs[1]).expect("the failure should be a terminal");
        assert!(matches!(
            terminal.outcome(),
            ModelOutcome::Failed { failure } if failure.category() == FailureCategory::ProviderFailure
        ));
        assert!(
            !outputs.iter().any(|output| assistant(output).is_some()),
            "no durable output may survive a failed interaction"
        );
    }

    #[tokio::test]
    async fn premature_body_end_records_a_failure_without_durable_outputs() {
        let input = concat!(
            "data: {\"index\":0,\"step\":{\"type\":\"model_output\"},\"event_type\":\"step.start\"}\n\n",
            "data: {\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"Hello\"},\"event_type\":\"step.delta\"}\n\n"
        );

        let outputs = collect_stream(input).await;
        assert_eq!(outputs.len(), 2, "the progress event then the failure");
        assert!(matches!(
            specific(&outputs[0]),
            Some(event) if event.persistence() == ConversationEventPersistence::Unpersisted
        ));
        let terminal = model_response(&outputs[1]).expect("the failure should be a terminal");
        assert!(matches!(
            terminal.outcome(),
            ModelOutcome::Failed { failure } if failure.category() == FailureCategory::StreamInterrupted
        ));
        assert!(
            !outputs
                .iter()
                .any(|output| assistant(output).is_some() || tool_request(output).is_some()),
            "no durable output may be reconstructed from an interrupted stream"
        );
    }

    #[tokio::test]
    async fn a_done_sentinel_before_a_terminal_is_recorded_as_a_failure() {
        let input = concat!(
            "data: {\"index\":0,\"step\":{\"type\":\"model_output\"},\"event_type\":\"step.start\"}\n\n",
            "data: {\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"Hello\"},\"event_type\":\"step.delta\"}\n\n",
            "data: [DONE]\n\n"
        );

        let outputs = collect_stream(input).await;
        assert_eq!(outputs.len(), 2);
        let terminal = model_response(&outputs[1]).expect("the failure should be a terminal");
        assert!(matches!(
            terminal.outcome(),
            ModelOutcome::Failed { failure } if failure.category() == FailureCategory::InvalidProviderResponse
        ));
    }

    #[tokio::test]
    async fn malformed_json_is_recorded_as_a_failure() {
        let outputs = collect_stream("data: not-json\n\n").await;
        let terminal = model_response(&outputs[0]).expect("the failure should be a terminal");
        assert!(matches!(
            terminal.outcome(),
            ModelOutcome::Failed { failure } if failure.category() == FailureCategory::InvalidProviderResponse
        ));
    }

    #[tokio::test]
    async fn a_mid_stream_provider_error_yields_only_a_failed_terminal() {
        let input = concat!(
            "data: {\"error\":{\"message\":\"late failure\",\"code\":\"internal_error\"},\"event_type\":\"error\"}\n\n",
            "data: [DONE]\n\n"
        );

        let outputs = collect_stream(input).await;
        assert_eq!(
            outputs.len(),
            1,
            "a failed response produces no durable outputs"
        );
        let terminal = model_response(&outputs[0]).expect("the failure should be a terminal");
        assert!(matches!(
            terminal.outcome(),
            ModelOutcome::Failed { failure } if failure.category() == FailureCategory::ProviderFailure
        ));
    }

    #[tokio::test]
    async fn a_context_limit_stream_error_is_a_context_limit_terminal() {
        let input = concat!(
            "data: {\"error\":{\"message\":\"context length exceeded\",\"code\":\"context_length_exceeded\"},\"event_type\":\"error\"}\n\n",
            "data: [DONE]\n\n"
        );

        let outputs = collect_stream(input).await;
        let terminal = model_response(&outputs[0]).expect("the failure should be a terminal");
        assert!(matches!(
            terminal.outcome(),
            ModelOutcome::Failed { failure } if failure.category() == FailureCategory::ContextLimitExceeded
        ));
    }

    #[tokio::test]
    async fn an_incomplete_interaction_is_a_failed_terminal() {
        let input = concat!(
            "data: {\"interaction\":{\"id\":\"v1_4\",\"status\":\"incomplete\"},\"event_type\":\"interaction.completed\"}\n\n",
            "data: [DONE]\n\n"
        );

        let outputs = collect_stream(input).await;
        assert_eq!(outputs.len(), 1);
        let terminal = model_response(&outputs[0]).expect("the failure should be a terminal");
        assert!(matches!(
            terminal.outcome(),
            ModelOutcome::Failed { failure } if failure.category() == FailureCategory::ProviderFailure
        ));
        assert_eq!(terminal.continuation(), ModelContinuation::Complete);
    }

    #[test]
    fn event_types_must_agree_with_payload_types() {
        assert_eq!(
            resolve_event_type(&json!({ "event_type": "interaction.completed" }), None)
                .expect("valid"),
            "interaction.completed"
        );
        assert!(
            resolve_event_type(
                &json!({ "event_type": "interaction.completed" }),
                Some("step.delta".to_owned())
            )
            .is_err()
        );
    }
}
