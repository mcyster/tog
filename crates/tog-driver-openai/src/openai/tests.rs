use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::str::FromStr;
use std::thread;

use futures_util::{StreamExt, stream};
use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use tog_conversation::{
    AssistantResponse, Conversation, ConversationEvent, ConversationEventId,
    ConversationEventPayload, ConversationHistory, ConversationId, Instruction, InstructionSet,
    ModelContinuation, ModelData, ModelId, ModelOutcome, ModelRequest, ModelSource,
    ModelSpecificEvent, Observation, ObservationSource, ProviderId, ToolOutcome, ToolRequest,
    ToolResponse, TurnStart, User, UserContent,
};
use tog_model_driver::{
    ModelDriver, ModelDriverOutput, ModelInputEvent, ModelOutputStream, ModelRequestInput,
};
use tog_tool::{FailureCategory, ToolDefinition, ToolName};

fn input_events<'a>(conversation: &'a dyn Conversation) -> Vec<ModelInputEvent<'a>> {
    let request_id = last_model_request_id(conversation);
    ModelRequestInput::new(conversation, request_id)
        .expect("the model request input should resolve")
        .events()
        .collect()
}

use super::{
    ModelDriverEvent, OpenAiError, OpenAiModelDriver, ResponseByteStream,
    classify_response_failure, model_output_stream, provider_tool, semantic_input,
};

fn conversation_event(
    conversation_id: ConversationId,
    content: ConversationEventPayload,
) -> ConversationEvent {
    ConversationEvent::new(conversation_id, content)
}

fn user_event(conversation_id: ConversationId, text: &str) -> ConversationEvent {
    conversation_event(
        conversation_id,
        ConversationEventPayload::User(
            User::new(vec![UserContent::Text(text.to_owned())])
                .expect("the user event should be valid"),
        ),
    )
}

fn turn_and_request(
    conversation_id: ConversationId,
    text: &str,
) -> (ConversationEvent, ConversationEvent, ConversationEvent) {
    let user = user_event(conversation_id, text);
    let turn_start = conversation_event(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(Some(user.id()), user.id())),
    );
    let model_request = conversation_event(
        conversation_id,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(
                turn_start.id(),
                source(),
                turn_start.id(),
                Vec::new(),
                None,
                None,
            )
            .expect("the model request should be valid"),
        ),
    );
    (user, turn_start, model_request)
}

fn current_request(
    conversation_id: ConversationId,
    turn_id: ConversationEventId,
    input_through: ConversationEventId,
) -> ConversationEvent {
    conversation_event(
        conversation_id,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(turn_id, source(), input_through, Vec::new(), None, None)
                .expect("the model request should be valid"),
        ),
    )
}

fn instruction(source: &str, content: &str) -> Instruction {
    Instruction::try_new(source.to_owned(), content.to_owned())
        .expect("the instruction should be valid")
}

fn instruction_set(instructions: Vec<Instruction>) -> InstructionSet {
    InstructionSet::try_new(instructions).expect("the instruction set should be valid")
}

#[test]
fn semantic_input_projects_canonical_events_and_ignores_auxiliary_records() {
    let conversation_id = ConversationId::new();
    let (user, turn_start, prior_request) = turn_and_request(conversation_id, "Hello");
    let request_id = prior_request.id();
    let reasoning_record = conversation_event(
        conversation_id,
        ConversationEventPayload::ModelSpecificEvent(
            ModelSpecificEvent::new(
                request_id,
                "reasoning".to_owned(),
                1,
                json!({}),
                Some("Thinking.".to_owned()),
            )
            .expect("the reasoning event should be valid"),
        ),
    );
    let assistant_record = conversation_event(
        conversation_id,
        ConversationEventPayload::AssistantResponse(
            AssistantResponse::new(request_id, "Hello.".to_owned())
                .expect("the assistant response should be valid"),
        ),
    );
    let request = current_request(conversation_id, turn_start.id(), assistant_record.id());
    let conversation = ConversationHistory::from_events(vec![
        user,
        turn_start,
        prior_request,
        reasoning_record,
        assistant_record,
        request,
    ])
    .expect("the conversation should be valid");

    assert_eq!(
        semantic_input(&input_events(&conversation)),
        json!([
            { "role": "user", "content": "Hello" },
            { "role": "assistant", "content": "Hello." }
        ])
    );
}

fn tool_definition(name: &str) -> ToolDefinition {
    ToolDefinition::try_new(
        ToolName::try_new(name.to_owned()).expect("the tool name should be valid"),
        Some("Run a command.".to_owned()),
        schemars::json_schema!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "properties": { "command": { "type": "string" } }
        }),
        Some(schemars::json_schema!({ "type": "object" })),
    )
    .expect("the tool definition should be valid")
}

#[test]
fn provider_tools_translate_definitions_without_mutating_them() {
    let definition = tool_definition("shell");

    let provider_tool = provider_tool(&definition);

    assert_eq!(provider_tool["type"], "function");
    assert_eq!(provider_tool["name"], "shell");
    assert_eq!(provider_tool["description"], "Run a command.");
    assert_eq!(
        provider_tool["parameters"],
        json!({
            "type": "object",
            "properties": { "command": { "type": "string" } }
        })
    );
    assert!(
        definition
            .input_schema()
            .as_value()
            .get("$schema")
            .is_some(),
        "the recorded definition must keep its schema metadata"
    );
}

#[test]
fn semantic_input_reconstructs_tool_requests_and_responses() {
    let conversation_id = ConversationId::new();
    let (user, turn_start, prior_request) = turn_and_request(conversation_id, "Run pwd");
    let request_id = prior_request.id();
    let model_data = ModelData::new(Map::from_iter([(
        "call_id".to_owned(),
        Value::String("call_native".to_owned()),
    )]))
    .expect("the model data should be valid");
    let request = ToolRequest::try_new(
        request_id,
        ToolName::try_new("shell".to_owned()).expect("the tool name should be valid"),
        json!({ "command": "pwd" }),
        Some(model_data),
    )
    .expect("the tool request should be valid");
    let tool_request_record = conversation_event(
        conversation_id,
        ConversationEventPayload::ToolRequest(request),
    );
    let tool_request_id = tool_request_record.id();
    let response_record = conversation_event(
        conversation_id,
        ConversationEventPayload::ToolResponse(ToolResponse::new(
            tool_request_id,
            ToolOutcome::succeeded(json!({ "stdout": "/tmp\n" })),
        )),
    );
    let request = current_request(conversation_id, turn_start.id(), response_record.id());
    let conversation = ConversationHistory::from_events(vec![
        user,
        turn_start,
        prior_request,
        tool_request_record,
        response_record,
        request,
    ])
    .expect("the conversation should be valid");

    assert_eq!(
        semantic_input(&input_events(&conversation)),
        json!([
            { "role": "user", "content": "Run pwd" },
            {
                "type": "function_call",
                "call_id": "call_native",
                "name": "shell",
                "arguments": "{\"command\":\"pwd\"}"
            },
            {
                "type": "function_call_output",
                "call_id": "call_native",
                "output": "{\"type\":\"succeeded\",\"value\":{\"stdout\":\"/tmp\\n\"}}"
            }
        ])
    );
}

fn response_byte_stream(chunks: Vec<Vec<u8>>) -> ResponseByteStream {
    stream::iter(chunks.into_iter().map(Ok::<Vec<u8>, OpenAiError>)).boxed()
}

fn one_byte_chunks(input: &str) -> Vec<Vec<u8>> {
    input.as_bytes().iter().map(|byte| vec![*byte]).collect()
}

async fn collect_driver_events(input: &str) -> Vec<Result<ModelDriverEvent, OpenAiError>> {
    model_output_stream(response_byte_stream(vec![input.as_bytes().to_vec()]))
        .collect()
        .await
}

async fn collect_events(input: &str) -> Vec<Result<ModelDriverEvent, OpenAiError>> {
    collect_driver_events(input).await
}

#[tokio::test]
async fn several_sse_events_yield_reasoning_before_the_answer_and_a_terminal() {
    let input = concat!(
        "data: {\"type\":\"response.reasoning_text.delta\",\"delta\":\"Detailed \"}\n\n",
        "data: {\"type\":\"response.reasoning_text.done\",\"text\":\"Detailed thought\"}\n\n",
        "data: {\"type\":\"response.reasoning_summary_text.done\",\"text\":\"Summary\"}\n\n",
        "data: {\"type\":\"response.output_text.done\",\"text\":\"Answer\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{}}\n\n"
    );

    let events = collect_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the response stream should parse");

    assert_eq!(events.len(), 4);
    let ModelDriverEvent::ModelSpecificEvent {
        event_type,
        message,
    } = &events[0]
    else {
        panic!("the first event should be reasoning");
    };
    assert_eq!(event_type, "reasoning");
    assert_eq!(message.as_deref(), Some("Detailed thought"));
    let ModelDriverEvent::ModelSpecificEvent {
        event_type,
        message,
    } = &events[1]
    else {
        panic!("the second event should be a reasoning summary");
    };
    assert_eq!(event_type, "reasoning_summary");
    assert_eq!(message.as_deref(), Some("Summary"));
    assert!(matches!(
        &events[2],
        ModelDriverEvent::AssistantResponse { content } if content == "Answer"
    ));
    assert!(matches!(
        &events[3],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Succeeded,
            continuation: ModelContinuation::Complete,
            ..
        }
    ));
}

#[tokio::test]
async fn a_completed_refusal_is_a_failed_terminal() {
    let input = concat!(
        "data: {\"type\":\"response.refusal.delta\",\"delta\":\"I cannot \"}\n\n",
        "data: {\"type\":\"response.refusal.done\",\"refusal\":\"I cannot comply.\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{}}\n\n"
    );

    let events = collect_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the refusal stream should parse");

    assert_eq!(events.len(), 1);
    assert!(matches!(
        &events[0],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Failed { failure },
            continuation: ModelContinuation::Complete,
            ..
        } if failure.category() == FailureCategory::Refusal
            && failure.message() == "I cannot comply."
    ));
}

#[tokio::test]
async fn several_sse_events_in_one_chunk_yield_reasoning_before_the_answer() {
    let input = concat!(
        "data: {\"type\":\"response.reasoning_text.delta\",\"delta\":\"Detailed \"}\n\n",
        "data: {\"type\":\"response.reasoning_text.done\",\"text\":\"Detailed thought\"}\n\n",
        "data: {\"type\":\"response.reasoning_summary_text.done\",\"text\":\"Summary\"}\n\n",
        "data: {\"type\":\"response.output_text.done\",\"text\":\"Answer\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{}}\n\n"
    );

    let events = collect_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the response stream should parse");

    assert_eq!(events.len(), 4);
    assert!(matches!(
        &events[2],
        ModelDriverEvent::AssistantResponse { content } if content == "Answer"
    ));
}

#[tokio::test]
async fn arbitrary_byte_boundaries_crlf_multiline_data_and_event_fields_parse() {
    let input = concat!(
        "event: response.output_text.delta\r\n",
        "data: {\"delta\":\r\n",
        "data: \"Hello\"}\r\n\r\n",
        "event: response.output_text.done\r\n",
        "data: {}\r\n\r\n",
        "event: response.completed\r\n",
        "data: {\"response\":{}}\r\n\r\n",
        "data: [DONE]\r\n\r\n"
    );
    let mut model_events = model_output_stream(response_byte_stream(one_byte_chunks(input)));

    let model_event = model_events
        .next()
        .await
        .expect("the stream should yield an event")
        .expect("the event should be valid");

    assert!(matches!(
        model_event,
        ModelDriverEvent::AssistantResponse { ref content } if content == "Hello"
    ));
    assert!(matches!(
        model_events.next().await,
        Some(Ok(ModelDriverEvent::Terminal { .. }))
    ));
    assert!(model_events.next().await.is_none());
}

#[tokio::test]
async fn a_completed_function_call_becomes_a_portable_tool_request() {
    let input = concat!(
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"shell\",\"arguments\":\"\"}}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"output_index\":0,\"delta\":\"{\\\"command\\\":\"}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"output_index\":0,\"delta\":\"\\\"pwd\\\"}\"}\n\n",
        "data: {\"type\":\"response.function_call_arguments.done\",\"item_id\":\"fc_1\",\"output_index\":0,\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{}}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the function call stream should parse");

    assert_eq!(events.len(), 2);
    let ModelDriverEvent::ToolRequest {
        tool_name,
        arguments,
        provider_call_id,
    } = &events[0]
    else {
        panic!("the output should be a tool request");
    };
    assert_eq!(tool_name.as_str(), "shell");
    assert_eq!(arguments, &json!({ "command": "pwd" }));
    assert_eq!(provider_call_id.as_deref(), Some("call_1"));
    assert!(matches!(
        &events[1],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Succeeded,
            continuation: ModelContinuation::Continue,
            ..
        }
    ));
}

#[tokio::test]
async fn partially_streamed_function_arguments_are_never_executed() {
    let input = concat!(
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"shell\",\"arguments\":\"\"}}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"output_index\":0,\"delta\":\"{\\\"command\\\":\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{}}\n\n"
    );

    let results = collect_events(input).await;

    assert_eq!(results.len(), 1);
    assert!(matches!(results[0], Err(OpenAiError::InvalidResponse(_))));
}

#[tokio::test]
async fn a_late_stream_failure_follows_the_completed_model_event() {
    let input = concat!(
        "data: {\"type\":\"response.output_text.done\",\"text\":\"Hello\"}\n\n",
        "data: {\"type\":\"error\",\"message\":\"late failure\"}\n\n"
    );
    let mut model_events =
        model_output_stream(response_byte_stream(vec![input.as_bytes().to_vec()]));

    let completed_event = model_events
        .next()
        .await
        .expect("the stream should yield an event")
        .expect("the completed event should be valid");
    assert!(matches!(
        completed_event,
        ModelDriverEvent::AssistantResponse { content } if content == "Hello"
    ));
    assert!(matches!(
        model_events.next().await,
        Some(Err(OpenAiError::Provider(_)))
    ));
    assert!(model_events.next().await.is_none());
}

#[tokio::test]
async fn premature_body_end_is_a_stream_interruption() {
    let input = "data: {\"type\":\"response.output_text.done\",\"text\":\"Hello\"}\n\n";
    let mut model_events =
        model_output_stream(response_byte_stream(vec![input.as_bytes().to_vec()]));

    assert!(matches!(
        model_events.next().await,
        Some(Ok(ModelDriverEvent::AssistantResponse { .. }))
    ));
    assert!(matches!(
        model_events.next().await,
        Some(Err(OpenAiError::StreamInterrupted(_)))
    ));
}

#[tokio::test]
async fn missing_response_completed_is_a_stream_error_even_after_done() {
    let input = concat!(
        "data: {\"type\":\"response.output_text.done\",\"text\":\"Hello\"}\n\n",
        "data: [DONE]\n\n"
    );
    let mut model_events =
        model_output_stream(response_byte_stream(vec![input.as_bytes().to_vec()]));

    assert!(matches!(
        model_events.next().await,
        Some(Ok(ModelDriverEvent::AssistantResponse { .. }))
    ));
    assert!(matches!(
        model_events.next().await,
        Some(Err(OpenAiError::InvalidResponse(_)))
    ));
}

#[tokio::test]
async fn response_completed_fallback_does_not_duplicate_a_done_event() {
    let input = concat!(
        "data: {\"type\":\"response.output_text.done\",\"text\":\"Answer\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"output\":[{\"content\":[{\"type\":\"output_text\",\"text\":\"Answer\"}]}]}}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the response stream should parse");

    let assistant_count = events
        .iter()
        .filter(|event| matches!(event, ModelDriverEvent::AssistantResponse { .. }))
        .count();
    assert_eq!(assistant_count, 1);
}

#[tokio::test]
async fn a_completed_response_supplies_function_call_arguments_as_a_fallback() {
    let input = concat!(
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"shell\",\"arguments\":\"\"}}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"output\":[{\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"shell\",\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"}]}}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the fallback function call should parse");

    assert_eq!(events.len(), 2);
    assert!(matches!(
        &events[0],
        ModelDriverEvent::ToolRequest { arguments, .. }
            if arguments == &json!({ "command": "pwd" })
    ));
}

#[tokio::test]
async fn malformed_json_is_a_stream_error() {
    let mut events =
        model_output_stream(response_byte_stream(vec![b"data: not-json\n\n".to_vec()]));

    assert!(matches!(
        events.next().await,
        Some(Err(OpenAiError::InvalidResponse(_)))
    ));
}

#[test]
fn response_statuses_map_to_typed_driver_errors() {
    assert!(matches!(
        classify_response_failure(StatusCode::UNAUTHORIZED, "unauthorized".to_owned()),
        Err(OpenAiError::Authentication(_))
    ));
    assert!(matches!(
        classify_response_failure(StatusCode::TOO_MANY_REQUESTS, "slow down".to_owned()),
        Err(OpenAiError::RateLimited(_))
    ));
    assert!(matches!(
        classify_response_failure(StatusCode::BAD_REQUEST, "bad request".to_owned()),
        Err(OpenAiError::InvalidRequest(_))
    ));
    assert!(matches!(
        classify_response_failure(StatusCode::INTERNAL_SERVER_ERROR, "failed".to_owned()),
        Err(OpenAiError::Provider(_))
    ));
}

#[test]
fn a_context_limit_http_response_is_a_semantic_context_limit() {
    let result = classify_response_failure(
        StatusCode::BAD_REQUEST,
        json!({ "error": { "code": "context_length_exceeded" } }).to_string(),
    );
    assert!(result.is_ok());
}

fn source() -> ModelSource {
    ModelSource::new(
        ProviderId::from_str("openai").expect("the provider identifier should be valid"),
        ModelId::from_str("gpt-5.6").expect("the model identifier should be valid"),
    )
}

fn test_conversation(text: &str) -> ConversationHistory {
    let conversation_id = ConversationId::new();
    let (user, turn_start, model_request) = turn_and_request(conversation_id, text);
    ConversationHistory::from_events(vec![user, turn_start, model_request])
        .expect("the conversation should be valid")
}

fn last_model_request_id(conversation: &dyn Conversation) -> ConversationEventId {
    conversation
        .events()
        .iter()
        .rev()
        .find_map(|event| match event.payload() {
            ConversationEventPayload::ModelRequest(_) => Some(event.id()),
            _ => None,
        })
        .expect("the conversation has a model request")
}

fn driver_request(conversation: &dyn Conversation) -> ModelRequestInput<'_> {
    let request_id = last_model_request_id(conversation);
    ModelRequestInput::new(conversation, request_id)
        .expect("the model request input should resolve")
}

fn read_request(connection: &TcpStream) {
    let _ = read_request_body(connection);
}

fn read_request_body(connection: &TcpStream) -> Value {
    let mut reader = BufReader::new(
        connection
            .try_clone()
            .expect("the request connection should clone"),
    );
    let mut content_length = None;
    loop {
        let mut header = String::new();
        reader
            .read_line(&mut header)
            .expect("the request header should read");
        if header == "\r\n" {
            break;
        }
        if let Some(length) = header.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = Some(
                length
                    .trim()
                    .parse::<usize>()
                    .expect("the content length should be numeric"),
            );
        }
    }
    let mut body = vec![0; content_length.expect("the request should have a body")];
    reader
        .read_exact(&mut body)
        .expect("the request body should read");
    serde_json::from_slice(&body).expect("the request body should be JSON")
}

#[tokio::test]
async fn invoke_emits_outputs_and_a_terminal_model_response() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
    let address = listener
        .local_addr()
        .expect("the mock server address should be available");
    let server = thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("the mock server should accept");
        read_request(&connection);
        let response_body = concat!(
            "data: {\"type\":\"response.reasoning_text.done\",\"text\":\"Reasoning\"}\n\n",
            "data: {\"type\":\"response.output_text.done\",\"text\":\"Answer\"}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{}}\n\n",
            "data: [DONE]\n\n"
        );
        write!(
            connection,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
            response_body.len()
        )
        .expect("the mock response should write");
    });
    let driver = OpenAiModelDriver {
        http_client: reqwest::Client::new(),
        api_key: "test-key".to_owned(),
        responses_url: format!("http://{address}/responses"),
        source: source(),
    };

    let conversation = test_conversation("Hello");
    let mut model_events = driver
        .invoke(driver_request(&conversation))
        .await
        .expect("the invocation should establish its stream");
    let first = expect_single(&mut model_events).await;
    assert!(matches!(first, ModelDriverOutput::ModelSpecificEvent(_)));
    let second = expect_single(&mut model_events).await;
    assert!(matches!(second, ModelDriverOutput::AssistantResponse(_)));
    let terminal = expect_single(&mut model_events).await;
    assert!(matches!(
        terminal,
        ModelDriverOutput::ModelResponse(response)
            if matches!(response.outcome(), ModelOutcome::Succeeded)
    ));
    assert!(model_events.next().await.is_none());
    server.join().expect("the mock server should stop");
}

#[tokio::test]
async fn invoke_supplies_the_effective_instructions_to_the_provider() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
    let address = listener
        .local_addr()
        .expect("the mock server address should be available");
    let server = thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("the mock server should accept");
        let request = read_request_body(&connection);
        assert_eq!(
            request["instructions"], "[file:AGENTS.md]\nRevised.",
            "the effective instructions must be supplied, ordered by source and content"
        );
        let response_body = concat!(
            "data: {\"type\":\"response.output_text.done\",\"text\":\"Answer\"}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{}}\n\n",
            "data: [DONE]\n\n"
        );
        write!(
            connection,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
            response_body.len()
        )
        .expect("the mock response should write");
    });
    let driver = OpenAiModelDriver {
        http_client: reqwest::Client::new(),
        api_key: "test-key".to_owned(),
        responses_url: format!("http://{address}/responses"),
        source: source(),
    };

    let conversation_id = ConversationId::new();
    let first = conversation_event(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set(vec![
            instruction("cli", "Be concise."),
            instruction("file:AGENTS.md", "Follow the guidelines."),
        ])),
    );
    let second = conversation_event(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set(vec![instruction(
            "cli",
            "Be concise.",
        )])),
    );
    let revised = conversation_event(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set(vec![instruction(
            "file:AGENTS.md",
            "Revised.",
        )])),
    );
    let turn_start = conversation_event(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(None, revised.id())),
    );
    let request = conversation_event(
        conversation_id,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(
                turn_start.id(),
                source(),
                revised.id(),
                Vec::new(),
                None,
                None,
            )
            .expect("the model request should be valid"),
        ),
    );
    let conversation =
        ConversationHistory::from_events(vec![first, second, revised, turn_start, request])
            .expect("the conversation should be valid");

    let mut model_events = driver
        .invoke(driver_request(&conversation))
        .await
        .expect("the invocation should establish its stream");
    while let Some(batch) = model_events.next().await {
        batch.expect("the batch should be valid");
    }
    server.join().expect("the mock server should stop");
}

async fn expect_single(stream: &mut ModelOutputStream) -> ModelDriverOutput {
    let batch = stream
        .next()
        .await
        .expect("the stream should yield a batch")
        .expect("the batch should be valid");
    let mut outputs = batch.into_outputs();
    assert_eq!(outputs.len(), 1, "the batch should hold one output");
    outputs.remove(0)
}

#[tokio::test]
async fn an_early_http_failure_produces_a_failed_terminal() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
    let address = listener
        .local_addr()
        .expect("the mock server address should be available");
    let server = thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("the mock server should accept");
        read_request(&connection);
        let body = "unauthorized";
        write!(
            connection,
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("the mock response should write");
    });
    let driver = OpenAiModelDriver {
        http_client: reqwest::Client::new(),
        api_key: "test-key".to_owned(),
        responses_url: format!("http://{address}/responses"),
        source: source(),
    };

    let conversation = test_conversation("Hello");
    let mut model_events = driver
        .invoke(driver_request(&conversation))
        .await
        .expect("the invocation should establish a stream");
    let batch = model_events
        .next()
        .await
        .expect("the stream should yield a failure batch")
        .expect("the failure batch should be valid")
        .into_outputs();
    assert_eq!(batch.len(), 1);
    assert!(matches!(
        &batch[0],
        ModelDriverOutput::ModelResponse(response)
            if matches!(
                response.outcome(),
                ModelOutcome::Failed { failure }
                    if failure.category() == FailureCategory::Authentication
            )
    ));
    assert!(model_events.next().await.is_none());
    server.join().expect("the mock server should stop");
}

#[tokio::test]
async fn a_context_limit_http_response_becomes_a_failed_terminal() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
    let address = listener
        .local_addr()
        .expect("the mock server address should be available");
    let server = thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("the mock server should accept");
        read_request(&connection);
        let body = json!({
            "error": {
                "code": "context_length_exceeded",
                "message": "raw provider details"
            }
        })
        .to_string();
        write!(
            connection,
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("the mock response should write");
    });
    let driver = OpenAiModelDriver {
        http_client: reqwest::Client::new(),
        api_key: "test-key".to_owned(),
        responses_url: format!("http://{address}/responses"),
        source: source(),
    };

    let conversation = test_conversation("Hello");
    let mut model_events = driver
        .invoke(driver_request(&conversation))
        .await
        .expect("the context-limit outcome should establish a semantic stream");
    let batch = model_events
        .next()
        .await
        .expect("the stream should yield a terminal batch")
        .expect("the terminal batch should be valid")
        .into_outputs();
    assert_eq!(batch.len(), 1);
    assert!(matches!(
        &batch[0],
        ModelDriverOutput::ModelResponse(response)
            if matches!(
                response.outcome(),
                ModelOutcome::Failed { failure }
                    if failure.category() == FailureCategory::ContextLimitExceeded
                        && failure.message() == "The model context limit was exceeded."
            )
    ));
    assert!(model_events.next().await.is_none());
    server.join().expect("the mock server should stop");
}

#[test]
fn semantic_input_translates_observation_items() {
    let observation = Observation::try_new(
        ObservationSource::try_new("cli.working_directory".to_owned())
            .expect("the observation source should be valid"),
        "/projects".to_owned(),
    )
    .expect("the observation should be valid");
    let removed = ObservationSource::try_new("time.current".to_owned())
        .expect("the observation source should be valid");
    let events = vec![
        ModelInputEvent::Observation {
            id: ConversationEventId::new(),
            observation: &observation,
        },
        ModelInputEvent::ObservationRemoved {
            id: ConversationEventId::new(),
            source: &removed,
        },
    ];

    assert_eq!(
        semantic_input(&events),
        json!([
            { "role": "user", "content": "[Observation] [cli.working_directory]: /projects" },
            { "role": "user", "content": "[Observation removed] time.current" }
        ]),
        "the driver must translate observation and removal items"
    );
}
