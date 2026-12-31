use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::str::FromStr;
use std::thread;

use futures_util::{StreamExt, stream};
use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use tog_conversation::{
    AssistantResponse, Conversation, ConversationEvent, ConversationEventId,
    ConversationEventPayload, ConversationEventPersistence, ConversationHistory, ConversationId,
    Instruction, InstructionSet, ModelContinuation, ModelData, ModelId, ModelOutcome, ModelRequest,
    ModelSource, Observation, ObservationSource, ProviderId, ToolOutcome, ToolRequest,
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
    ModelDriverEvent, OpenRouterCompletionsError, OpenRouterCompletionsModelDriver,
    ResponseByteStream, chat_messages, classify_response_failure, model_output_stream,
    provider_tool,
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

fn source() -> ModelSource {
    ModelSource::new(
        ProviderId::from_str("openrouter").expect("the provider should be valid"),
        ModelId::from_str("openrouter/auto").expect("the model should be valid"),
    )
}

#[test]
fn chat_messages_projects_canonical_events_and_ignores_auxiliary_records() {
    let conversation_id = ConversationId::new();
    let (user, turn_start, prior_request) = turn_and_request(conversation_id, "Hello");
    let request_id = prior_request.id();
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
        assistant_record,
        request,
    ])
    .expect("the conversation should be valid");

    assert_eq!(
        chat_messages(&input_events(&conversation), None),
        json!([
            { "role": "user", "content": "Hello" },
            { "role": "assistant", "content": "Hello." }
        ])
    );
}

#[test]
fn chat_messages_prepends_a_system_message_with_the_effective_instructions() {
    let conversation_id = ConversationId::new();
    let (user, turn_start, model_request) = turn_and_request(conversation_id, "Hello");
    let conversation = ConversationHistory::from_events(vec![user, turn_start, model_request])
        .expect("the conversation should be valid");
    let instruction_set = InstructionSet::try_new(vec![
        Instruction::try_new("cli".to_owned(), "Be concise.".to_owned())
            .expect("the instruction should be valid"),
        Instruction::try_new(
            "file:AGENTS.md".to_owned(),
            "Follow the guidelines.".to_owned(),
        )
        .expect("the instruction should be valid"),
    ])
    .expect("the instruction set should be valid");

    let messages = chat_messages(&input_events(&conversation), Some(&instruction_set));

    assert_eq!(
        messages[0],
        json!({
            "role": "system",
            "content": "[cli]\nBe concise.\n\n[file:AGENTS.md]\nFollow the guidelines."
        }),
        "the system message must carry the ordered, source-labeled instructions"
    );
    assert_eq!(messages[1]["role"], "user");

    let without_instructions = chat_messages(&input_events(&conversation), None);
    assert_eq!(
        without_instructions[0]["role"], "user",
        "no system message must appear when the instruction set is empty or absent"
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
fn provider_tools_translate_definitions_into_chat_function_format() {
    let definition = tool_definition("shell");

    let provider_tool = provider_tool(&definition);

    assert_eq!(provider_tool["type"], "function");
    assert_eq!(provider_tool["function"]["name"], "shell");
    assert_eq!(provider_tool["function"]["description"], "Run a command.");
    assert_eq!(
        provider_tool["function"]["parameters"],
        json!({
            "type": "object",
            "properties": { "command": { "type": "string" } }
        })
    );
    assert!(
        provider_tool["function"]["parameters"]
            .get("$schema")
            .is_none(),
        "the provider parameter schema must drop record schema metadata"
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
fn chat_messages_reconstructs_tool_requests_and_responses() {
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
        chat_messages(&input_events(&conversation), None),
        json!([
            { "role": "user", "content": "Run pwd" },
            {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_native",
                    "type": "function",
                    "function": {
                        "name": "shell",
                        "arguments": "{\"command\":\"pwd\"}"
                    }
                }]
            },
            {
                "role": "tool",
                "tool_call_id": "call_native",
                "content": "{\"type\":\"succeeded\",\"value\":{\"stdout\":\"/tmp\\n\"}}"
            }
        ])
    );
}

fn tool_request_event(
    conversation_id: ConversationId,
    model_request_id: ConversationEventId,
    name: &str,
    arguments: Value,
    data: Option<ModelData>,
) -> ConversationEvent {
    conversation_event(
        conversation_id,
        ConversationEventPayload::ToolRequest(
            ToolRequest::try_new(
                model_request_id,
                ToolName::try_new(name.to_owned()).expect("the tool name should be valid"),
                arguments,
                data,
            )
            .expect("the tool request should be valid"),
        ),
    )
}

#[test]
fn chat_messages_merges_parallel_tool_calls_into_one_assistant_message() {
    let conversation_id = ConversationId::new();
    let (user, turn_start, prior_request) = turn_and_request(conversation_id, "Run both");
    let request_id = prior_request.id();
    let first_request = tool_request_event(
        conversation_id,
        request_id,
        "shell",
        json!({ "command": "pwd" }),
        None,
    );
    let second_request = tool_request_event(
        conversation_id,
        request_id,
        "shell",
        json!({ "command": "ls" }),
        None,
    );
    let first_request_id = first_request.id();
    let second_request_id = second_request.id();
    let first_response = conversation_event(
        conversation_id,
        ConversationEventPayload::ToolResponse(ToolResponse::new(
            first_request_id,
            ToolOutcome::succeeded(json!({ "stdout": "/" })),
        )),
    );
    let second_response = conversation_event(
        conversation_id,
        ConversationEventPayload::ToolResponse(ToolResponse::new(
            second_request_id,
            ToolOutcome::succeeded(json!({ "stdout": "/" })),
        )),
    );
    let request = current_request(conversation_id, turn_start.id(), second_response.id());
    let conversation = ConversationHistory::from_events(vec![
        user,
        turn_start,
        prior_request,
        first_request,
        second_request,
        first_response,
        second_response,
        request,
    ])
    .expect("the conversation should be valid");

    let messages = chat_messages(&input_events(&conversation), None);
    let tool_calls = messages
        .as_array()
        .expect("the messages should be an array")
        .iter()
        .filter(|message| message.get("tool_calls").is_some())
        .collect::<Vec<_>>();
    assert_eq!(
        tool_calls.len(),
        1,
        "both tool calls must share one assistant message"
    );
    assert_eq!(
        tool_calls[0]["tool_calls"].as_array().map(Vec::len),
        Some(2)
    );
    let first_call_id = tool_calls[0]["tool_calls"][0]["id"]
        .as_str()
        .expect("the first call should carry its fallback id");
    let second_call_id = tool_calls[0]["tool_calls"][1]["id"]
        .as_str()
        .expect("the second call should carry its fallback id");
    assert_ne!(first_call_id, second_call_id, "call ids must stay distinct");
}

#[test]
fn chat_messages_falls_back_to_the_event_id_when_no_provider_call_id() {
    let conversation_id = ConversationId::new();
    let (user, turn_start, prior_request) = turn_and_request(conversation_id, "Run pwd");
    let request_id = prior_request.id();
    let request_record = tool_request_event(
        conversation_id,
        request_id,
        "shell",
        json!({ "command": "pwd" }),
        None,
    );
    let fallback_id = request_record.id();
    let response_record = conversation_event(
        conversation_id,
        ConversationEventPayload::ToolResponse(ToolResponse::new(
            fallback_id,
            ToolOutcome::succeeded(json!({ "stdout": "/tmp\n" })),
        )),
    );
    let request = current_request(conversation_id, turn_start.id(), response_record.id());
    let conversation = ConversationHistory::from_events(vec![
        user,
        turn_start,
        prior_request,
        request_record,
        response_record,
        request,
    ])
    .expect("the conversation should be valid");

    let messages = chat_messages(&input_events(&conversation), None);
    let messages = messages
        .as_array()
        .expect("the messages should be an array");
    let assistant = messages
        .iter()
        .find(|message| message.get("tool_calls").is_some())
        .expect("the assistant tool call should be present");
    let tool = messages
        .iter()
        .find(|message| message["role"] == "tool")
        .expect("the tool response should be present");
    assert_eq!(assistant["tool_calls"][0]["id"], fallback_id.to_string());
    assert_eq!(tool["tool_call_id"], fallback_id.to_string());
}

fn response_byte_stream(chunks: Vec<Vec<u8>>) -> ResponseByteStream {
    stream::iter(
        chunks
            .into_iter()
            .map(Ok::<Vec<u8>, OpenRouterCompletionsError>),
    )
    .boxed()
}

async fn collect_driver_events(
    input: &str,
) -> Vec<Result<ModelDriverEvent, OpenRouterCompletionsError>> {
    model_output_stream(response_byte_stream(vec![input.as_bytes().to_vec()]))
        .collect()
        .await
}

#[tokio::test]
async fn content_deltas_emit_partial_events_then_one_assistant_response_and_a_terminal() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"Hello \"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"world\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":4}}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the response stream should parse");

    assert_eq!(events.len(), 4, "partial events, answer, then terminal");
    assert!(matches!(
        &events[0],
        ModelDriverEvent::ModelSpecificEvent {
            event_type,
            message: Some(message),
            ..
        } if event_type == "content_delta" && message == "Hello "
    ));
    assert!(matches!(
        &events[1],
        ModelDriverEvent::ModelSpecificEvent {
            event_type,
            message: Some(message),
            ..
        } if event_type == "content_delta" && message == "world"
    ));
    assert!(matches!(
        &events[2],
        ModelDriverEvent::AssistantResponse { content } if content == "Hello world"
    ));
    assert!(matches!(
        &events[3],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Succeeded,
            continuation: ModelContinuation::Complete,
            usage: Some(_),
        }
    ));
}

#[tokio::test]
async fn multiple_stream_chunks_in_one_byte_batch_parse() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the response stream should parse");

    assert_eq!(events.len(), 3, "partial event, answer, then terminal");
    assert!(matches!(
        &events[0],
        ModelDriverEvent::ModelSpecificEvent {
            message: Some(message),
            ..
        } if message == "Hello"
    ));
    assert!(matches!(
        &events[1],
        ModelDriverEvent::AssistantResponse { content } if content == "Hello"
    ));
    assert!(matches!(
        &events[2],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Succeeded,
            continuation: ModelContinuation::Complete,
            ..
        }
    ));
}

#[tokio::test]
async fn a_null_content_delta_does_not_fail_a_tool_call_chunk() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":null,\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"shell\",\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the null content chunk should parse");

    assert!(matches!(
        &events[0],
        ModelDriverEvent::ModelSpecificEvent {
            event_type,
            ..
        } if event_type == "tool_call_arguments_delta"
    ));
    assert!(matches!(
        &events[1],
        ModelDriverEvent::ToolRequest {
            tool_name,
            ..
        } if tool_name.as_str() == "shell"
    ));
    assert!(matches!(
        &events[2],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Succeeded,
            continuation: ModelContinuation::Continue,
            ..
        }
    ));
}

#[tokio::test]
async fn a_whitespace_only_content_delta_is_emitted() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\" \"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"world\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the whitespace stream should parse");

    assert_eq!(
        events.len(),
        5,
        "three partial events, answer, then terminal"
    );
    assert!(matches!(
        &events[0],
        ModelDriverEvent::ModelSpecificEvent { message: Some(message), .. }
            if message == "Hello"
    ));
    assert!(matches!(
        &events[1],
        ModelDriverEvent::ModelSpecificEvent { message: Some(message), .. }
            if message == " "
    ));
    assert!(matches!(
        &events[2],
        ModelDriverEvent::ModelSpecificEvent { message: Some(message), .. }
            if message == "world"
    ));
    assert!(matches!(
        &events[3],
        ModelDriverEvent::AssistantResponse { content } if content == "Hello world"
    ));
    assert!(matches!(
        &events[4],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Succeeded,
            continuation: ModelContinuation::Complete,
            ..
        }
    ));
}

#[tokio::test]
async fn usage_arriving_after_finish_reason_is_captured_before_the_terminal() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":4}}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the deferred usage stream should parse");

    let terminal = events
        .iter()
        .find(|event| matches!(event, ModelDriverEvent::Terminal { .. }))
        .expect("the terminal should be emitted");
    assert!(matches!(
        terminal,
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Succeeded,
            continuation: ModelContinuation::Complete,
            usage: Some(_),
        }
    ));
}

#[tokio::test]
async fn streamed_tool_calls_become_a_portable_tool_request() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"shell\",\"arguments\":\"\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the tool call stream should parse");

    assert_eq!(
        events.len(),
        3,
        "argument delta, tool request, then terminal"
    );
    assert!(matches!(
        &events[0],
        ModelDriverEvent::ModelSpecificEvent {
            event_type,
            payload,
            message: Some(message),
        } if event_type == "tool_call_arguments_delta"
            && payload["call_id"] == "call_1"
            && message == "{\"command\":\"pwd\"}"
    ));
    let ModelDriverEvent::ToolRequest {
        tool_name,
        arguments,
        provider_call_id,
    } = &events[1]
    else {
        panic!("the output should be a tool request");
    };
    assert_eq!(tool_name.as_str(), "shell");
    assert_eq!(arguments, &json!({ "command": "pwd" }));
    assert_eq!(provider_call_id.as_deref(), Some("call_1"));
    assert!(matches!(
        &events[2],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Succeeded,
            continuation: ModelContinuation::Continue,
            ..
        }
    ));
}

#[tokio::test]
async fn parallel_tool_calls_are_accumulated_by_index() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"shell\",\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"}},{\"index\":1,\"id\":\"call_2\",\"function\":{\"name\":\"shell\",\"arguments\":\"{\\\"command\\\":\\\"ls\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the tool call stream should parse");

    assert_eq!(
        events.len(),
        5,
        "two argument deltas, two tool requests, then terminal"
    );
    assert!(matches!(
        &events[0],
        ModelDriverEvent::ModelSpecificEvent {
            event_type,
            payload,
            message: Some(message),
        } if event_type == "tool_call_arguments_delta"
            && payload["call_id"] == "call_1"
            && message == "{\"command\":\"pwd\"}"
    ));
    assert!(matches!(
        &events[1],
        ModelDriverEvent::ModelSpecificEvent {
            event_type,
            payload,
            message: Some(message),
        } if event_type == "tool_call_arguments_delta"
            && payload["call_id"] == "call_2"
            && message == "{\"command\":\"ls\"}"
    ));
    let ModelDriverEvent::ToolRequest {
        arguments: first,
        provider_call_id: first_call_id,
        ..
    } = &events[2]
    else {
        panic!("the first output should be a tool request");
    };
    let ModelDriverEvent::ToolRequest {
        arguments: second,
        provider_call_id: second_call_id,
        ..
    } = &events[3]
    else {
        panic!("the second output should be a tool request");
    };
    assert_eq!(first, &json!({ "command": "pwd" }));
    assert_eq!(first_call_id.as_deref(), Some("call_1"));
    assert_eq!(second, &json!({ "command": "ls" }));
    assert_eq!(second_call_id.as_deref(), Some("call_2"));
    assert!(matches!(
        &events[4],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Succeeded,
            continuation: ModelContinuation::Continue,
            ..
        }
    ));
}

#[tokio::test]
async fn interleaved_tool_call_fragments_carry_their_call_ids() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"shell\",\"arguments\":\"\"}},{\"index\":1,\"id\":\"call_2\",\"function\":{\"name\":\"shell\",\"arguments\":\"\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"}},{\"index\":1,\"function\":{\"arguments\":\"{\\\"command\\\":\\\"ls\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the interleaved tool call stream should parse");

    let partials = events
        .iter()
        .filter_map(|event| match event {
            ModelDriverEvent::ModelSpecificEvent {
                event_type,
                payload,
                message,
            } if event_type == "tool_call_arguments_delta" => Some((payload, message)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(partials.len(), 2, "one argument delta per tool call");
    assert_eq!(partials[0].0["call_id"], "call_1");
    assert_eq!(partials[0].1.as_deref(), Some("{\"command\":\"pwd\"}"));
    assert_eq!(partials[1].0["call_id"], "call_2");
    assert_eq!(partials[1].1.as_deref(), Some("{\"command\":\"ls\"}"));

    let requests = events
        .iter()
        .filter_map(|event| match event {
            ModelDriverEvent::ToolRequest {
                arguments,
                provider_call_id,
                ..
            } => Some((arguments, provider_call_id.as_deref())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].0, &json!({ "command": "pwd" }));
    assert_eq!(requests[0].1, Some("call_1"));
    assert_eq!(requests[1].0, &json!({ "command": "ls" }));
    assert_eq!(requests[1].1, Some("call_2"));
}

#[tokio::test]
async fn split_argument_fragments_retain_the_call_id_across_chunks() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"shell\",\"arguments\":\"\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"command\\\":\\\"pw\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"d\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the split argument stream should parse");

    let partials = events
        .iter()
        .filter_map(|event| match event {
            ModelDriverEvent::ModelSpecificEvent {
                event_type,
                payload,
                message,
            } if event_type == "tool_call_arguments_delta" => Some((payload, message)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(partials.len(), 2);
    assert_eq!(partials[0].0["call_id"], "call_1");
    assert_eq!(partials[0].1.as_deref(), Some("{\"command\":\"pw"));
    assert_eq!(partials[1].0["call_id"], "call_1");
    assert_eq!(partials[1].1.as_deref(), Some("d\"}"));

    let request = events
        .iter()
        .find_map(|event| match event {
            ModelDriverEvent::ToolRequest {
                arguments,
                provider_call_id,
                ..
            } => Some((arguments, provider_call_id.as_deref())),
            _ => None,
        })
        .expect("the completed tool request should be present");
    assert_eq!(request.0, &json!({ "command": "pwd" }));
    assert_eq!(request.1, Some("call_1"));
}

#[tokio::test]
async fn tool_call_fragments_without_an_id_omit_the_correlation_payload() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"shell\",\"arguments\":\"\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the id-less tool call stream should parse");

    assert!(matches!(
        &events[0],
        ModelDriverEvent::ModelSpecificEvent {
            event_type,
            payload,
            message: Some(message),
        } if event_type == "tool_call_arguments_delta"
            && payload.get("call_id").is_none()
            && message == "{\"command\":\"pwd\"}"
    ));
    assert!(matches!(
        &events[1],
        ModelDriverEvent::ToolRequest {
            arguments,
            provider_call_id: None,
            ..
        } if arguments == &json!({ "command": "pwd" })
    ));
}

#[tokio::test]
async fn a_tool_calls_finish_without_tool_calls_is_a_stream_error() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let results = collect_driver_events(input).await;

    assert_eq!(results.len(), 1);
    assert!(matches!(
        results[0],
        Err(OpenRouterCompletionsError::InvalidResponse(_))
    ));
}

#[tokio::test]
async fn malformed_json_is_a_stream_error() {
    let mut events =
        model_output_stream(response_byte_stream(vec![b"data: not-json\n\n".to_vec()]));

    assert!(matches!(
        events.next().await,
        Some(Err(OpenRouterCompletionsError::InvalidResponse(_)))
    ));
}

#[tokio::test]
async fn premature_body_end_before_finish_is_a_stream_interruption() {
    let input =
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"},\"finish_reason\":null}]}\n\n";
    let mut events = model_output_stream(response_byte_stream(vec![input.as_bytes().to_vec()]));

    assert!(matches!(
        events.next().await,
        Some(Ok(ModelDriverEvent::ModelSpecificEvent { message: Some(message), .. }))
            if message == "Hello"
    ));
    assert!(matches!(
        events.next().await,
        Some(Err(OpenRouterCompletionsError::StreamInterrupted(_)))
    ));
}

#[tokio::test]
async fn a_done_sentinel_before_finish_is_an_invalid_response() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"},\"finish_reason\":null}]}\n\n",
        "data: [DONE]\n\n"
    );
    let mut events = model_output_stream(response_byte_stream(vec![input.as_bytes().to_vec()]));

    assert!(matches!(
        events.next().await,
        Some(Ok(ModelDriverEvent::ModelSpecificEvent { message: Some(message), .. }))
            if message == "Hello"
    ));
    assert!(matches!(
        events.next().await,
        Some(Err(OpenRouterCompletionsError::InvalidResponse(_)))
    ));
}

#[tokio::test]
async fn content_after_completion_is_a_stream_error() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"again\"},\"finish_reason\":null}]}\n\n",
        "data: [DONE]\n\n"
    );

    let results = collect_driver_events(input).await;

    assert_eq!(
        results.len(),
        3,
        "partial event, answer, then the late error"
    );
    assert!(matches!(
        results[0],
        Ok(ModelDriverEvent::ModelSpecificEvent { .. })
    ));
    assert!(matches!(
        results[1],
        Ok(ModelDriverEvent::AssistantResponse { .. })
    ));
    assert!(matches!(
        results[2],
        Err(OpenRouterCompletionsError::InvalidResponse(_))
    ));
}

#[tokio::test]
async fn a_length_finish_is_a_failed_terminal() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"},\"finish_reason\":\"length\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the length finish should parse");

    assert_eq!(events.len(), 2, "partial event then the failed terminal");
    assert!(matches!(
        &events[0],
        ModelDriverEvent::ModelSpecificEvent {
            event_type,
            message: Some(message),
            ..
        } if event_type == "content_delta" && message == "Hello"
    ));
    assert!(matches!(
        &events[1],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Failed { failure },
            continuation: ModelContinuation::Complete,
            ..
        } if failure.category() == FailureCategory::ProviderFailure
    ));
}

#[tokio::test]
async fn a_content_filter_finish_is_a_refusal_terminal() {
    let input = concat!(
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"content_filter\"}]}\n\n",
        "data: [DONE]\n\n"
    );

    let events = collect_driver_events(input)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("the content filter should parse");

    assert!(matches!(
        &events[0],
        ModelDriverEvent::Terminal {
            outcome: ModelOutcome::Failed { failure },
            continuation: ModelContinuation::Complete,
            ..
        } if failure.category() == FailureCategory::Refusal
    ));
}

#[test]
fn response_statuses_map_to_typed_driver_errors() {
    assert!(matches!(
        classify_response_failure(StatusCode::UNAUTHORIZED, "unauthorized".to_owned()),
        Err(OpenRouterCompletionsError::Authentication(_))
    ));
    assert!(matches!(
        classify_response_failure(StatusCode::TOO_MANY_REQUESTS, "slow down".to_owned()),
        Err(OpenRouterCompletionsError::RateLimited(_))
    ));
    assert!(matches!(
        classify_response_failure(StatusCode::BAD_REQUEST, "bad request".to_owned()),
        Err(OpenRouterCompletionsError::InvalidRequest(_))
    ));
    assert!(matches!(
        classify_response_failure(StatusCode::INTERNAL_SERVER_ERROR, "failed".to_owned()),
        Err(OpenRouterCompletionsError::Provider(_))
    ));
}

#[test]
fn a_context_limit_http_response_is_a_semantic_context_limit() {
    let result = classify_response_failure(
        StatusCode::BAD_REQUEST,
        json!({ "error": { "message": "maximum context length exceeded" } }).to_string(),
    );
    assert!(result.is_ok());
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

fn read_request(connection: &TcpStream) -> Value {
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

fn mock_driver(address: std::net::SocketAddr) -> OpenRouterCompletionsModelDriver {
    OpenRouterCompletionsModelDriver {
        http_client: reqwest::Client::new(),
        api_key: "test-key".to_owned(),
        chat_completions_url: format!("http://{address}/chat/completions"),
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
async fn invoke_emits_outputs_and_a_terminal_model_response() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
    let address = listener
        .local_addr()
        .expect("the mock server address should be available");
    let server = thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("the mock server should accept");
        let request = read_request(&connection);
        assert_eq!(request["model"], "openrouter/auto");
        assert_eq!(request["stream"], true);
        assert_eq!(request["messages"][0]["content"], "Hello");
        let response_body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Answer\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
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
        panic!("the first output should be an intermediate content delta");
    };
    assert_eq!(
        first_event.persistence(),
        ConversationEventPersistence::Unpersisted,
        "the intermediate content delta must not be persisted"
    );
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
async fn invoke_emits_a_tool_request_from_streamed_tool_calls() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
    let address = listener
        .local_addr()
        .expect("the mock server address should be available");
    let server = thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("the mock server should accept");
        read_request(&connection);
        let tool_call_body = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"shell\",\"arguments\":\"{\\\"command\\\":\\\"pwd\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        write!(
            connection,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{tool_call_body}",
            tool_call_body.len()
        )
        .expect("the tool call response should write");
    });
    let driver = mock_driver(address);

    let conversation = test_conversation("Run pwd");
    let mut model_events = driver
        .invoke(driver_request(&conversation))
        .await
        .expect("the invocation should establish its stream");
    let argument_delta = expect_single(&mut model_events).await;
    let ModelDriverOutput::ModelSpecificEvent(delta_event) = &argument_delta else {
        panic!("the first output should be a tool-call argument delta");
    };
    assert_eq!(
        delta_event.persistence(),
        ConversationEventPersistence::Unpersisted,
        "the intermediate tool-call fragment must not be persisted"
    );
    let tool_request = expect_single(&mut model_events).await;
    assert!(matches!(
        &tool_request,
        ModelDriverOutput::ToolRequest(request)
            if request.tool_name().as_str() == "shell"
    ));
    if let ModelDriverOutput::ToolRequest(request) = &tool_request {
        assert_eq!(
            request
                .data()
                .and_then(|data| data.content().get("call_id"))
                .and_then(Value::as_str),
            Some("call_1"),
            "the durable tool request preserves the provider call id"
        );
    }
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
        let body = json!({ "error": { "message": "maximum context length exceeded" } }).to_string();
        write!(
            connection,
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("the mock response should write");
    });
    let driver = mock_driver(address);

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
fn chat_messages_translates_observation_items() {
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
        chat_messages(&events, None),
        json!([
            { "role": "user", "content": "[Observation] [cli.working_directory]: /projects" },
            { "role": "user", "content": "[Observation removed] time.current" }
        ]),
        "the driver must translate observation and removal items"
    );
}
