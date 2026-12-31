use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::str::FromStr;
use std::thread;

use futures_util::StreamExt;
use serde_json::{Map, Value};

use super::{GeminiInteractionsModelDriver, PROVIDER_PAYLOAD_VERSION, THOUGHT_EVENT_TYPE};
use tog_conversation::{
    Conversation, ConversationEvent, ConversationEventId, ConversationEventPayload,
    ConversationEventPersistence, ConversationHistory, ConversationId, Instruction, InstructionSet,
    ModelId, ModelOutcome, ModelRequest, ModelSource, ModelSpecificEvent, ProviderId, TurnStart,
    User, UserContent,
};
use tog_model_driver::{ModelDriver, ModelDriverOutput, ModelOutputStream, ModelRequestInput};
use tog_tool::{ToolDefinition, ToolName};

pub(super) fn conversation_event(
    conversation_id: ConversationId,
    content: ConversationEventPayload,
) -> ConversationEvent {
    ConversationEvent::new(conversation_id, content)
}

pub(super) fn user_event(conversation_id: ConversationId, text: &str) -> ConversationEvent {
    conversation_event(
        conversation_id,
        ConversationEventPayload::User(
            User::new(vec![UserContent::Text(text.to_owned())])
                .expect("the user event should be valid"),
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

pub(super) fn turn_and_request(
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

pub(super) fn current_request(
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

pub(super) fn source() -> ModelSource {
    ModelSource::new(
        ProviderId::from_str("gemini").expect("the provider should be valid"),
        ModelId::from_str("gemini-helium").expect("the model should be valid"),
    )
}

pub(super) fn tool_definition(name: &str) -> ToolDefinition {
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

pub(super) fn thought_event(
    request_id: ConversationEventId,
    signature: Option<&str>,
    summary: Value,
) -> ConversationEventPayload {
    thought_event_with_version(request_id, signature, PROVIDER_PAYLOAD_VERSION, summary)
}

pub(super) fn thought_event_with_version(
    request_id: ConversationEventId,
    signature: Option<&str>,
    version: u32,
    summary: Value,
) -> ConversationEventPayload {
    let mut payload = Map::new();
    if let Some(signature) = signature {
        payload.insert("signature".to_owned(), Value::String(signature.to_owned()));
    }
    payload.insert("summary".to_owned(), summary);
    ConversationEventPayload::ModelSpecificEvent(
        ModelSpecificEvent::new(
            request_id,
            THOUGHT_EVENT_TYPE.to_owned(),
            version,
            Value::Object(payload),
            Some("Thinking.".to_owned()),
        )
        .expect("the thought event should be valid"),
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

fn read_request(connection: &TcpStream) -> (Value, Option<String>) {
    let mut reader = BufReader::new(
        connection
            .try_clone()
            .expect("the request connection should clone"),
    );
    let mut content_length = None;
    let mut api_key = None;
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
        if let Some(value) = header.to_ascii_lowercase().strip_prefix("x-goog-api-key:") {
            api_key = Some(value.trim().to_owned());
        }
    }
    let mut body = vec![0; content_length.expect("the request should have a body")];
    reader
        .read_exact(&mut body)
        .expect("the request body should read");
    let request = serde_json::from_slice(&body).expect("the request body should be JSON");
    (request, api_key)
}

fn mock_driver(address: std::net::SocketAddr) -> GeminiInteractionsModelDriver {
    GeminiInteractionsModelDriver {
        http_client: reqwest::Client::new(),
        api_key: "test-key".to_owned(),
        interactions_url: format!("http://{address}/interactions"),
        source: source(),
    }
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
async fn invoke_streams_unpersisted_progress_then_the_completed_output_and_usage() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
    let address = listener
        .local_addr()
        .expect("the mock server address should be available");
    let server = thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("the mock server should accept");
        let (request, api_key) = read_request(&connection);
        assert_eq!(api_key.as_deref(), Some("test-key"));
        assert_eq!(request["model"], "gemini-helium");
        assert_eq!(request["stream"], true);
        assert_eq!(request["store"], false);
        assert_eq!(request["input"][0]["type"], "user_input");
        assert_eq!(request["input"][0]["content"][0]["text"], "Hello");
        let response_body = concat!(
            "event: step.start\ndata: {\"index\":0,\"step\":{\"type\":\"model_output\"},\"event_type\":\"step.start\"}\n\n",
            "event: step.delta\ndata: {\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"Answer\"},\"event_type\":\"step.delta\"}\n\n",
            "event: step.stop\ndata: {\"index\":0,\"event_type\":\"step.stop\"}\n\n",
            "event: interaction.completed\ndata: {\"interaction\":{\"id\":\"v1_1\",\"status\":\"completed\",\"usage\":{\"total_input_tokens\":10,\"total_output_tokens\":5,\"total_tokens\":15}},\"event_type\":\"interaction.completed\"}\n\n",
            "event: done\ndata: [DONE]\n\n"
        );
        write!(
            connection,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
            response_body.len()
        )
        .expect("the mock response should write");
    });
    let driver = mock_driver(address);

    let conversation = test_conversation("Hello");
    let mut model_events = driver
        .invoke(driver_request(&conversation))
        .await
        .expect("the invocation should establish its stream");
    let first = expect_single(&mut model_events).await;
    let ModelDriverOutput::ModelSpecificEvent(first_event) = &first else {
        panic!("the first output should be a content delta");
    };
    assert_eq!(first_event.provider_event_type(), "content_delta");
    assert_eq!(
        first_event.persistence(),
        ConversationEventPersistence::Unpersisted,
        "the intermediate content delta must not be persisted"
    );
    let second = expect_single(&mut model_events).await;
    assert!(matches!(
        &second,
        ModelDriverOutput::AssistantResponse(response) if response.content() == "Answer"
    ));
    let terminal = expect_single(&mut model_events).await;
    let ModelDriverOutput::ModelResponse(response) = &terminal else {
        panic!("the final output should be a model response");
    };
    assert!(matches!(response.outcome(), ModelOutcome::Succeeded));
    assert_eq!(
        response.usage().and_then(|usage| usage.input_tokens()),
        Some(10)
    );
    assert_eq!(
        response.usage().and_then(|usage| usage.total_tokens()),
        Some(15)
    );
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
        let (request, _) = read_request(&connection);
        assert_eq!(
            request["system_instruction"], "[cli]\nBe concise.",
            "the interaction request must carry the ordered, source-labeled instructions"
        );
        let response_body = concat!(
            "event: step.start\ndata: {\"index\":0,\"step\":{\"type\":\"model_output\"},\"event_type\":\"step.start\"}\n\n",
            "event: step.delta\ndata: {\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"Answer\"},\"event_type\":\"step.delta\"}\n\n",
            "event: step.stop\ndata: {\"index\":0,\"event_type\":\"step.stop\"}\n\n",
            "event: interaction.completed\ndata: {\"interaction\":{\"id\":\"v1_1\",\"status\":\"completed\",\"usage\":{\"total_input_tokens\":10,\"total_output_tokens\":5,\"total_tokens\":15}},\"event_type\":\"interaction.completed\"}\n\n",
            "event: done\ndata: [DONE]\n\n"
        );
        write!(
            connection,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
            response_body.len()
        )
        .expect("the mock response should write");
    });
    let driver = mock_driver(address);

    let conversation_id = ConversationId::new();
    let first = conversation_event(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set(vec![instruction(
            "cli",
            "Be concise.",
        )])),
    );
    let cleared = conversation_event(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set(Vec::new())),
    );
    let latest = conversation_event(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set(vec![instruction(
            "cli",
            "Be concise.",
        )])),
    );
    let turn_start = conversation_event(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(None, latest.id())),
    );
    let request = current_request(conversation_id, turn_start.id(), latest.id());
    let conversation =
        ConversationHistory::from_events(vec![first, cleared, latest, turn_start, request])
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

#[tokio::test]
async fn an_interrupted_stream_records_a_failure_without_durable_outputs() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
    let address = listener
        .local_addr()
        .expect("the mock server address should be available");
    let server = thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("the mock server should accept");
        let _ = read_request(&connection);
        let response_body = concat!(
            "event: step.start\ndata: {\"index\":0,\"step\":{\"id\":\"call_1\",\"type\":\"function_call\",\"name\":\"shell\",\"arguments\":{}},\"event_type\":\"step.start\"}\n\n",
            "event: step.delta\ndata: {\"index\":0,\"delta\":{\"type\":\"arguments_delta\",\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"},\"event_type\":\"step.delta\"}\n\n"
        );
        write!(
            connection,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
            response_body.len()
        )
        .expect("the interrupted response should write");
    });
    let driver = mock_driver(address);

    let conversation = test_conversation("Run pwd");
    let mut model_events = driver
        .invoke(driver_request(&conversation))
        .await
        .expect("the invocation should establish its stream");
    let mut outputs = Vec::new();
    while let Some(batch) = model_events.next().await {
        outputs.extend(batch.expect("the batch should be valid").into_outputs());
    }
    assert_eq!(outputs.len(), 2, "unpersisted progress then the failure");
    assert!(matches!(
        &outputs[0],
        ModelDriverOutput::ModelSpecificEvent(event)
            if event.persistence() == ConversationEventPersistence::Unpersisted
    ));
    assert!(matches!(
        &outputs[1],
        ModelDriverOutput::ModelResponse(response)
            if matches!(response.outcome(), ModelOutcome::Failed { .. })
    ));
    assert!(
        !outputs.iter().any(|output| matches!(
            output,
            ModelDriverOutput::ToolRequest(_) | ModelDriverOutput::AssistantResponse(_)
        )),
        "no tool request or answer may survive an interrupted stream, so no tool runs"
    );
    server.join().expect("the mock server should stop");
}

#[tokio::test]
async fn an_early_http_failure_produces_a_failed_terminal() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
    let address = listener
        .local_addr()
        .expect("the mock server address should be available");
    let server = thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("the mock server should accept");
        let _ = read_request(&connection);
        let body = "unauthorized";
        write!(
            connection,
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("the mock response should write");
    });
    let driver = mock_driver(address);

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
                    if failure.category() == tog_tool::FailureCategory::Authentication
            )
    ));
    assert!(model_events.next().await.is_none());
    server.join().expect("the mock server should stop");
}
