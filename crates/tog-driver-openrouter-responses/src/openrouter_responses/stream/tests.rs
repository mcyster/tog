use futures_util::StreamExt;
use serde_json::json;

use super::{
    ConversationEventId, ModelDriverOutput, ModelDriverOutputBatch, OpenRouterResponsesError,
    ProcessEventResult, ResponseByteStream, StreamInterpreterState, model_output_stream,
    process_event, resolve_event_type,
};
use crate::sse::ServerSentEvent;
use tog::conversation::{
    AssistantResponse, ConversationEventPersistence, ModelContinuation, ModelOutcome,
    ModelResponse, ToolRequest,
};
use tog::tool::FailureCategory;

fn response_byte_stream(chunks: Vec<Vec<u8>>) -> ResponseByteStream {
    futures_util::stream::iter(
        chunks
            .into_iter()
            .map(Ok::<Vec<u8>, OpenRouterResponsesError>),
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
            "{\"type\":\"response.output_text.delta\",\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"delta\":\"Hello\"}",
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

#[test]
fn intermediate_done_events_are_ignored() {
    let mut state = StreamInterpreterState::default();
    let results = process_event(
        event(
            "{\"type\":\"response.output_text.done\",\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"text\":\"Hello\"}",
        ),
        ConversationEventId::new(),
        &mut state,
    )
    .expect("the done event should process");
    let ProcessEventResult::Batches(batches) = results else {
        panic!("the done event should not end the stream");
    };
    assert!(
        batches.is_empty(),
        "intermediate done events must not produce durable output"
    );
}

#[tokio::test]
async fn content_deltas_stream_progress_then_the_completed_output_array_supplies_durable_outputs() {
    let input = concat!(
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"delta\":\"Hello \"}\n\n",
        "data: {\"type\":\"response.content_part.delta\",\"response_id\":\"resp_1\",\"output_index\":0,\"content_index\":0,\"item_id\":\"msg_1\",\"part\":{\"type\":\"output_text\",\"text\":\"world\"}}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"id\":\"msg_1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Hello world\",\"annotations\":[]}]}],\"usage\":{\"input_tokens\":10,\"output_tokens\":5,\"output_tokens_details\":{\"reasoning_tokens\":2},\"input_tokens_details\":{\"cached_tokens\":3},\"total_tokens\":15,\"cost\":0.0002}}}\n\n",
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
    assert_eq!(usage.cache_read_input_tokens(), Some(3));
    assert_eq!(usage.reasoning_output_tokens(), Some(2));
    assert_eq!(usage.cost_usd(), Some(0.0002));
}

#[tokio::test]
async fn the_completed_output_array_reconstructs_outputs_in_order() {
    let input = concat!(
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"output\":[",
        "{\"type\":\"reasoning\",\"id\":\"rs_1\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"Thinking.\"}],\"encrypted_content\":\"gAAAA-secret\"},",
        "{\"type\":\"message\",\"id\":\"msg_1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Answer\",\"annotations\":[]}]},",
        "{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"shell\",\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"}",
        "]}}\n\n",
        "data: [DONE]\n\n"
    );

    let outputs = collect_stream(input).await;
    assert_eq!(
        outputs.len(),
        4,
        "reasoning replay, answer, tool request, then terminal"
    );
    assert!(matches!(
        specific(&outputs[0]),
        Some(event) if event.provider_event_type() == "response_reasoning_item"
            && event.persistence() == ConversationEventPersistence::Durable
            && event.payload()["item_id"] == "rs_1"
            && event.message() == Some("Thinking.")
    ));
    assert!(matches!(
        assistant(&outputs[1]),
        Some(response) if response.content() == "Answer"
    ));
    assert!(matches!(
        tool_request(&outputs[2]),
        Some(request) if request.tool_name().as_str() == "shell"
            && request.arguments() == &json!({ "command": "pwd" })
            && request.data().and_then(|data| data.content().get("call_id")).and_then(serde_json::Value::as_str)
                == Some("call_1")
    ));
    let terminal = model_response(&outputs[3]).expect("the final output should be a terminal");
    assert!(matches!(terminal.outcome(), ModelOutcome::Succeeded));
    assert_eq!(terminal.continuation(), ModelContinuation::Continue);
}

#[tokio::test]
async fn a_reasoning_only_completed_response_requests_continuation() {
    let input = concat!(
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"output\":[",
        "{\"type\":\"reasoning\",\"id\":\"rs_1\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"Thinking.\"}],\"encrypted_content\":\"gAAAA-secret\"}",
        "]}}\n\n",
        "data: [DONE]\n\n"
    );

    let outputs = collect_stream(input).await;
    assert_eq!(outputs.len(), 2, "reasoning replay then terminal");
    assert!(matches!(
        specific(&outputs[0]),
        Some(event) if event.persistence() == ConversationEventPersistence::Durable
    ));
    let terminal = model_response(&outputs[1]).expect("the terminal should be present");
    assert!(matches!(terminal.outcome(), ModelOutcome::Succeeded));
    assert_eq!(terminal.continuation(), ModelContinuation::Continue);
}

#[tokio::test]
async fn a_reasoning_item_without_replay_state_still_requests_continuation() {
    let input = concat!(
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"output\":[",
        "{\"type\":\"reasoning\",\"id\":\"rs_1\",\"summary\":[],\"content\":[{\"type\":\"reasoning_text\",\"text\":\"Thinking.\"}],\"encrypted_content\":null}",
        "]}}\n\n",
        "data: [DONE]\n\n"
    );

    let outputs = collect_stream(input).await;
    assert_eq!(
        outputs.len(),
        1,
        "only the terminal, no replay state to persist"
    );
    let terminal = model_response(&outputs[0]).expect("the terminal should be present");
    assert!(matches!(terminal.outcome(), ModelOutcome::Succeeded));
    assert_eq!(terminal.continuation(), ModelContinuation::Continue);
}

#[tokio::test]
async fn tool_argument_deltas_are_unpersisted_progress_correlated_by_call_id() {
    let input = concat!(
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"shell\",\"arguments\":\"\"}}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"output_index\":0,\"delta\":\"{\\\"command\\\":\\\"pwd\\\"}\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"output\":[{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"shell\",\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"}]}}\n\n",
        "data: [DONE]\n\n"
    );

    let outputs = collect_stream(input).await;
    assert_eq!(outputs.len(), 3, "argument delta, request, then terminal");
    assert!(matches!(
        specific(&outputs[0]),
        Some(event) if event.provider_event_type() == "tool_call_arguments_delta"
            && event.payload()["call_id"] == "call_1"
            && event.persistence() == ConversationEventPersistence::Unpersisted
            && event.message() == Some("{\"command\":\"pwd\"}")
    ));
    assert!(matches!(
        tool_request(&outputs[1]),
        Some(request) if request.data().and_then(|data| data.content().get("call_id")).and_then(serde_json::Value::as_str)
            == Some("call_1")
    ));
    let terminal = model_response(&outputs[2]).expect("the terminal should be present");
    assert_eq!(terminal.continuation(), ModelContinuation::Continue);
}

#[tokio::test]
async fn premature_body_end_records_a_failure_without_durable_outputs() {
    let input = "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"delta\":\"Hello\"}\n\n";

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
            .any(|output| { assistant(output).is_some() || tool_request(output).is_some() }),
        "no durable output may be reconstructed from an interrupted stream"
    );
}

#[tokio::test]
async fn a_done_sentinel_before_a_terminal_is_recorded_as_a_failure() {
    let input = concat!(
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"delta\":\"Hello\"}\n\n",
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
        "data: {\"type\":\"error\",\"message\":\"late failure\"}\n\n",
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
        "data: {\"type\":\"error\",\"code\":\"context_length_exceeded\"}\n\n",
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
async fn an_incomplete_response_is_a_failed_terminal() {
    let input = concat!(
        "data: {\"type\":\"response.incomplete\",\"response\":{\"id\":\"resp_1\",\"status\":\"incomplete\",\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n",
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
        resolve_event_type(&json!({ "type": "response.completed" }), None).expect("valid"),
        "response.completed"
    );
    assert!(
        resolve_event_type(
            &json!({ "type": "response.completed" }),
            Some("response.failed".to_owned())
        )
        .is_err()
    );
}
