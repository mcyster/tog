use std::str::FromStr;

use serde_json::{Map, json};

use super::super::PROVIDER_PAYLOAD_VERSION;
use super::super::tests::{
    conversation_event, source, thought_event, tool_definition, turn_and_request, user_event,
};
use super::interactions_input;
use tog::conversation::{
    AssistantResponse, Conversation, ConversationEventPayload, ConversationHistory, ConversationId,
    ModelData, ModelId, ModelRequest, ModelSource, ProviderId, ToolName, ToolOutcome, ToolRequest,
    ToolResponse, TurnStart,
};

#[test]
fn interactions_input_projects_canonical_events_in_order() {
    let conversation_id = ConversationId::new();
    let (turn_start, model_request) = turn_and_request(conversation_id);
    let request_id = model_request.event().id();
    let assistant = AssistantResponse::new(request_id, "Hello.".to_owned())
        .expect("the assistant response should be valid");
    let conversation = ConversationHistory::from_events(vec![
        user_event(conversation_id, 0, "Hello"),
        turn_start,
        model_request,
        conversation_event(
            conversation_id,
            3,
            ConversationEventPayload::AssistantResponse(assistant),
        ),
    ])
    .expect("the conversation should be valid");

    let input = interactions_input(conversation.events(), &source());
    assert_eq!(
        input,
        json!([
            {
                "type": "user_input",
                "content": [{ "type": "text", "text": "Hello" }]
            },
            {
                "type": "model_output",
                "content": [{ "type": "text", "text": "Hello." }]
            }
        ])
    );
}

#[test]
fn interactions_input_replays_thought_then_outputs_and_tool_results() {
    let conversation_id = ConversationId::new();
    let (turn_start, model_request) = turn_and_request(conversation_id);
    let request_id = model_request.event().id();
    let thought_record = conversation_event(
        conversation_id,
        3,
        thought_event(
            request_id,
            Some("thought_sig"),
            json!([{ "type": "text", "text": "Thinking." }]),
        ),
    );
    let assistant_record = conversation_event(
        conversation_id,
        4,
        ConversationEventPayload::AssistantResponse(
            AssistantResponse::new(request_id, "Let me check.".to_owned())
                .expect("the assistant response should be valid"),
        ),
    );
    let tool_request_record = conversation_event(
        conversation_id,
        5,
        ConversationEventPayload::ToolRequest(
            ToolRequest::try_new(
                request_id,
                ToolName::try_new("shell".to_owned()).expect("the tool name should be valid"),
                json!({ "command": "pwd" }),
                Some(
                    ModelData::new(Map::from_iter([("call_id".to_owned(), json!("call_1"))]))
                        .expect("the model data should be valid"),
                ),
            )
            .expect("the tool request should be valid"),
        ),
    );
    let tool_request_id = tool_request_record.event().id();
    let tool_response_record = conversation_event(
        conversation_id,
        6,
        ConversationEventPayload::ToolResponse(ToolResponse::new(
            tool_request_id,
            ToolOutcome::succeeded(json!({ "stdout": "/tmp\n" })),
        )),
    );
    let conversation = ConversationHistory::from_events(vec![
        user_event(conversation_id, 0, "Run pwd"),
        turn_start,
        model_request,
        thought_record,
        assistant_record,
        tool_request_record,
        tool_response_record,
    ])
    .expect("the conversation should be valid");

    assert_eq!(
        interactions_input(conversation.events(), &source()),
        json!([
            {
                "type": "user_input",
                "content": [{ "type": "text", "text": "Run pwd" }]
            },
            {
                "type": "thought",
                "signature": "thought_sig",
                "summary": [{ "type": "text", "text": "Thinking." }]
            },
            {
                "type": "model_output",
                "content": [{ "type": "text", "text": "Let me check." }]
            },
            {
                "type": "function_call",
                "name": "shell",
                "id": "call_1",
                "arguments": { "command": "pwd" }
            },
            {
                "type": "function_result",
                "name": "shell",
                "call_id": "call_1",
                "result": [{
                    "type": "text",
                    "text": "{\"type\":\"succeeded\",\"value\":{\"stdout\":\"/tmp\\n\"}}"
                }]
            }
        ])
    );
}

#[test]
fn interactions_input_skips_incompatible_thought_and_keeps_portable_outputs() {
    let conversation_id = ConversationId::new();
    let (turn_start, model_request) = turn_and_request(conversation_id);
    let request_id = model_request.event().id();
    let incompatible_event = conversation_event(
        conversation_id,
        3,
        super::super::tests::thought_event_with_version(
            request_id,
            Some("thought_old"),
            PROVIDER_PAYLOAD_VERSION + 1,
            json!([{ "type": "text", "text": "Old." }]),
        ),
    );
    let conversation = ConversationHistory::from_events(vec![
        user_event(conversation_id, 0, "Hello"),
        turn_start,
        model_request,
        incompatible_event,
    ])
    .expect("the conversation should be valid");

    assert_eq!(
        interactions_input(conversation.events(), &source()),
        json!([
            {
                "type": "user_input",
                "content": [{ "type": "text", "text": "Hello" }]
            }
        ]),
        "an incompatible thought payload must not be replayed"
    );
}

#[test]
fn interactions_input_falls_back_to_the_event_id_when_no_provider_call_id() {
    let conversation_id = ConversationId::new();
    let (turn_start, model_request) = turn_and_request(conversation_id);
    let request_id = model_request.event().id();
    let tool_request_record = conversation_event(
        conversation_id,
        3,
        ConversationEventPayload::ToolRequest(
            ToolRequest::try_new(
                request_id,
                ToolName::try_new("shell".to_owned()).expect("the tool name should be valid"),
                json!({ "command": "pwd" }),
                None,
            )
            .expect("the tool request should be valid"),
        ),
    );
    let tool_request_id = tool_request_record.event().id();
    let tool_response_record = conversation_event(
        conversation_id,
        4,
        ConversationEventPayload::ToolResponse(ToolResponse::new(
            tool_request_id,
            ToolOutcome::succeeded(json!({ "stdout": "/tmp\n" })),
        )),
    );
    let conversation = ConversationHistory::from_events(vec![
        user_event(conversation_id, 0, "Run pwd"),
        turn_start,
        model_request,
        tool_request_record,
        tool_response_record,
    ])
    .expect("the conversation should be valid");

    let input = interactions_input(conversation.events(), &source());
    assert_eq!(
        input[1]["id"],
        tool_request_id.to_string(),
        "the function call must fall back to the event id when no native call id exists"
    );
    assert_eq!(
        input[2]["call_id"],
        tool_request_id.to_string(),
        "the tool result must correlate through the same event id fallback"
    );
}

#[test]
fn interactions_input_skips_thought_from_a_different_model() {
    let conversation_id = ConversationId::new();
    let turn_start = conversation_event(
        conversation_id,
        1,
        ConversationEventPayload::TurnStart(TurnStart::new(None, 0)),
    );
    let previous_source = ModelSource::new(
        ProviderId::from_str("gemini").expect("the provider should be valid"),
        ModelId::from_str("gemini-2.5-pro").expect("the model should be valid"),
    );
    let model_request = conversation_event(
        conversation_id,
        2,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(
                turn_start.event().id(),
                previous_source,
                1,
                Vec::new(),
                None,
                None,
            )
            .expect("the model request should be valid"),
        ),
    );
    let request_id = model_request.event().id();
    let thought_record = conversation_event(
        conversation_id,
        3,
        thought_event(
            request_id,
            Some("thought_prev"),
            json!([{ "type": "text", "text": "Old." }]),
        ),
    );
    let conversation = ConversationHistory::from_events(vec![
        user_event(conversation_id, 0, "Hello"),
        turn_start,
        model_request,
        thought_record,
    ])
    .expect("the conversation should be valid");

    assert_eq!(
        interactions_input(conversation.events(), &source()),
        json!([
            {
                "type": "user_input",
                "content": [{ "type": "text", "text": "Hello" }]
            }
        ]),
        "a previous model's thought state must not be replayed to the current model"
    );
}

#[test]
fn provider_tools_translate_definitions_without_dropping_schema_metadata() {
    let definition = tool_definition("shell");

    let provider_tool = super::provider_tool(&definition);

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
        provider_tool["parameters"].get("$schema").is_none(),
        "the provider parameter schema must drop record schema metadata"
    );
    assert!(
        definition.parameters().as_value().get("$schema").is_some(),
        "the recorded definition must keep its schema metadata"
    );
}
