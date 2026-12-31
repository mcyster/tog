use std::str::FromStr;

use serde_json::{Map, json};

use super::super::PROVIDER_PAYLOAD_VERSION;
use super::super::tests::{
    conversation_event, current_request, reasoning_event, source, tool_definition,
    turn_and_request, user_event,
};
use super::responses_input;
use tog_conversation::{
    AssistantResponse, Conversation, ConversationEventId, ConversationEventPayload,
    ConversationHistory, ConversationId, ModelData, ModelId, ModelRequest, ModelSource,
    Observation, ObservationSource, ProviderId, ToolOutcome, ToolRequest, ToolResponse, TurnStart,
};
use tog_model_driver::{ModelInputEvent, ModelRequestInput};
use tog_tool::ToolName;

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

fn input_events<'a>(conversation: &'a dyn Conversation) -> Vec<ModelInputEvent<'a>> {
    let request_id = last_model_request_id(conversation);
    ModelRequestInput::new(conversation, request_id)
        .expect("the model request input should resolve")
        .events()
        .collect()
}

#[test]
fn responses_input_projects_canonical_events_in_order() {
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

    let input = responses_input(&input_events(&conversation), &source());
    assert_eq!(
        input,
        json!([
            {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Hello" }]
            },
            {
                "type": "message",
                "role": "assistant",
                "id": conversation.events()[3].id().to_string(),
                "status": "completed",
                "content": [{
                    "type": "output_text",
                    "text": "Hello.",
                    "annotations": []
                }]
            }
        ])
    );
}

#[test]
fn responses_input_replays_reasoning_then_each_model_call_outputs_and_tool_results() {
    let conversation_id = ConversationId::new();
    let (user, turn_start, prior_request) = turn_and_request(conversation_id, "Run pwd");
    let request_id = prior_request.id();
    let reasoning_record = conversation_event(
        conversation_id,
        reasoning_event(
            request_id,
            "rs_1",
            Some("gAAAA-secret"),
            json!([
                { "type": "summary_text", "text": "Thinking." }
            ]),
        ),
    );
    let assistant_record = conversation_event(
        conversation_id,
        ConversationEventPayload::AssistantResponse(
            AssistantResponse::new(request_id, "Let me check.".to_owned())
                .expect("the assistant response should be valid"),
        ),
    );
    let assistant_id = assistant_record.id();
    let tool_request_record = conversation_event(
        conversation_id,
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
    let tool_request_id = tool_request_record.id();
    let tool_response_record = conversation_event(
        conversation_id,
        ConversationEventPayload::ToolResponse(ToolResponse::new(
            tool_request_id,
            ToolOutcome::succeeded(json!({ "stdout": "/tmp\n" })),
        )),
    );
    let tool_response_id = tool_response_record.id();
    let request = current_request(conversation_id, turn_start.id(), tool_response_record.id());
    let conversation = ConversationHistory::from_events(vec![
        user,
        turn_start,
        prior_request,
        reasoning_record,
        assistant_record,
        tool_request_record,
        tool_response_record,
        request,
    ])
    .expect("the conversation should be valid");

    assert_eq!(
        responses_input(&input_events(&conversation), &source(),),
        json!([
            {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Run pwd" }]
            },
            {
                "type": "reasoning",
                "id": "rs_1",
                "summary": [{ "type": "summary_text", "text": "Thinking." }],
                "encrypted_content": "gAAAA-secret"
            },
            {
                "type": "message",
                "role": "assistant",
                "id": assistant_id.to_string(),
                "status": "completed",
                "content": [{
                    "type": "output_text",
                    "text": "Let me check.",
                    "annotations": []
                }]
            },
            {
                "type": "function_call",
                "id": tool_request_id.to_string(),
                "call_id": "call_1",
                "name": "shell",
                "arguments": "{\"command\":\"pwd\"}"
            },
            {
                "type": "function_call_output",
                "id": tool_response_id.to_string(),
                "call_id": "call_1",
                "output": "{\"type\":\"succeeded\",\"value\":{\"stdout\":\"/tmp\\n\"}}"
            }
        ])
    );
}

#[test]
fn responses_input_skips_incompatible_reasoning_items_and_keeps_portable_outputs() {
    let conversation_id = ConversationId::new();
    let (user, turn_start, model_request) = turn_and_request(conversation_id, "Hello");
    let request_id = model_request.id();
    let incompatible_event = conversation_event(
        conversation_id,
        super::super::tests::reasoning_event_with_version(
            request_id,
            "rs_old",
            PROVIDER_PAYLOAD_VERSION + 1,
            json!([
                { "type": "summary_text", "text": "Old." }
            ]),
        ),
    );
    let conversation =
        ConversationHistory::from_events(vec![user, turn_start, model_request, incompatible_event])
            .expect("the conversation should be valid");

    assert_eq!(
        responses_input(&input_events(&conversation), &source()),
        json!([
            {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Hello" }]
            }
        ]),
        "an incompatible reasoning payload must not be replayed"
    );
}

#[test]
fn responses_input_falls_back_to_the_event_id_when_no_provider_call_id() {
    let conversation_id = ConversationId::new();
    let (user, turn_start, prior_request) = turn_and_request(conversation_id, "Run pwd");
    let request_id = prior_request.id();
    let tool_request_record = conversation_event(
        conversation_id,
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
    let tool_request_id = tool_request_record.id();
    let tool_response_record = conversation_event(
        conversation_id,
        ConversationEventPayload::ToolResponse(ToolResponse::new(
            tool_request_id,
            ToolOutcome::succeeded(json!({ "stdout": "/tmp\n" })),
        )),
    );
    let request = current_request(conversation_id, turn_start.id(), tool_response_record.id());
    let conversation = ConversationHistory::from_events(vec![
        user,
        turn_start,
        prior_request,
        tool_request_record,
        tool_response_record,
        request,
    ])
    .expect("the conversation should be valid");

    let input = responses_input(&input_events(&conversation), &source());
    assert_eq!(
        input[1]["call_id"],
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
fn responses_input_skips_reasoning_from_a_different_model() {
    let conversation_id = ConversationId::new();
    let user = user_event(conversation_id, "Hello");
    let turn_start = conversation_event(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(Some(user.id()), user.id())),
    );
    let previous_source = ModelSource::new(
        ProviderId::from_str("openrouter").expect("the provider should be valid"),
        ModelId::from_str("deepseek/deepseek-v4-pro").expect("the model should be valid"),
    );
    let model_request = conversation_event(
        conversation_id,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(
                turn_start.id(),
                previous_source,
                turn_start.id(),
                Vec::new(),
                None,
                None,
            )
            .expect("the model request should be valid"),
        ),
    );
    let request_id = model_request.id();
    let reasoning_record = conversation_event(
        conversation_id,
        reasoning_event(
            request_id,
            "rs_prev",
            Some("gAAAA-prev"),
            json!([{ "type": "summary_text", "text": "Old." }]),
        ),
    );
    let conversation =
        ConversationHistory::from_events(vec![user, turn_start, model_request, reasoning_record])
            .expect("the conversation should be valid");

    assert_eq!(
        responses_input(&input_events(&conversation), &source()),
        json!([
            {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Hello" }]
            }
        ]),
        "a previous model's reasoning state must not be replayed to the current model"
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
        definition
            .input_schema()
            .as_value()
            .get("$schema")
            .is_some(),
        "the recorded definition must keep its schema metadata"
    );
}

#[test]
fn responses_input_translates_observation_items() {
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
        responses_input(&events, &source()),
        json!([
            {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "[Observation] [cli.working_directory]: /projects" }]
            },
            {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "[Observation removed] time.current" }]
            }
        ]),
        "the driver must translate observation and removal items"
    );
}
