use futures_util::StreamExt;
use serde_json::json;

use super::{
    ConversationEventId, GeminiInteractionsError, ModelDriverOutput, ModelDriverOutputBatch,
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
        event("{\"index\":0,\"step\":{\"type\":\"model_output\"},\"event_type\":\"step.start\"}"),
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
        resolve_event_type(&json!({ "event_type": "interaction.completed" }), None).expect("valid"),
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
