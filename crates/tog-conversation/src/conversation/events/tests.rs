use std::str::FromStr;

use serde_json::json;

use super::{
    AssistantResponse, Automation, Context, ConversationEventId, ConversationEventPersistence,
    Instruction, InstructionSet, InvalidInstruction, InvalidInstructionSet, InvalidModelResponse,
    InvalidModelSpecificEvent, InvalidObservation, InvalidObservationSource, InvalidUsage,
    InvalidUser, ModelContinuation, ModelData, ModelId, ModelOutcome, ModelRequest, ModelResponse,
    ModelSource, ModelSpecificEvent, Observation, ObservationRemoval, ObservationSource,
    ProviderId, ToolOutcome, ToolRequest, ToolResponse, TurnEnd, TurnOutcome, TurnStart, Usage,
    User, UserContent,
};
use crate::conversation::{ConversationEvent, ConversationEventPayload, ConversationId};
use tog_tool::{FailureCategory, OperationFailure, ToolDefinition, ToolName, ToolsetDefinition};

fn record(conversation_id: ConversationId, payload: ConversationEventPayload) -> ConversationEvent {
    ConversationEvent::new(conversation_id, payload)
}

#[test]
fn conversation_event_identifier_round_trips_through_its_display_and_serialized_forms() {
    let event_id = ConversationEventId::new();

    let serialized = serde_json::to_value(event_id).expect("the event identifier should serialize");
    assert_eq!(serialized, serde_json::Value::String(event_id.to_string()));
    let deserialized: ConversationEventId =
        serde_json::from_value(serialized).expect("the event identifier should parse");
    assert_eq!(deserialized, event_id);
}

#[test]
fn conversation_event_identifier_accepts_an_unprefixed_uuid() {
    let uuid_text = uuid::Uuid::now_v7().simple().to_string();

    let reparsed = ConversationEventId::from_str(&uuid_text)
        .expect("an unprefixed uuid should parse as an event identifier");

    assert_eq!(reparsed.to_string(), format!("evt_{uuid_text}"));
}

fn source() -> ModelSource {
    ModelSource::new(
        ProviderId::from_str("test").expect("the provider should be valid"),
        ModelId::from_str("test-model").expect("the model should be valid"),
    )
}

fn tool_definition(name: &str) -> ToolDefinition {
    ToolDefinition::try_new(
        ToolName::try_new(name.to_owned()).expect("the tool name should be valid"),
        Some("Run a command.".to_owned()),
        schemars::json_schema!({ "type": "object" }),
        Some(schemars::json_schema!({ "type": "object" })),
    )
    .expect("the tool definition should be valid")
}

fn instruction(source: &str, content: &str) -> Instruction {
    Instruction::try_new(source.to_owned(), content.to_owned())
        .expect("the instruction should be valid")
}

fn instruction_set(instructions: Vec<Instruction>) -> InstructionSet {
    InstructionSet::try_new(instructions).expect("the instruction set should be valid")
}

fn observation(source: &str, content: &str) -> Observation {
    Observation::try_new(
        ObservationSource::try_new(source.to_owned())
            .expect("the observation source should be valid"),
        content.to_owned(),
    )
    .expect("the observation should be valid")
}

#[test]
fn event_records_serialize_with_a_flat_type_discriminator() {
    let conversation_id = ConversationId::new();
    let user = record(
        conversation_id,
        ConversationEventPayload::User(
            User::new(vec![UserContent::Text("Hello".to_owned())])
                .expect("the user event should be valid"),
        ),
    );
    let value = serde_json::to_value(&user).expect("the record should serialize");
    assert_eq!(value["type"], "user");
    assert_eq!(
        value["content"][0],
        json!({ "type": "text", "value": "Hello" })
    );
    assert_eq!(
        value["conversation_id"],
        serde_json::to_value(conversation_id).expect("the id should serialize")
    );
    assert!(value["id"].is_string());
    assert!(value["timestamp"].is_string());
    assert!(value.get("class").is_none());
    assert!(value.get("kind").is_none());
    assert!(value.get("event").is_none());
    assert!(value.get("payload").is_none());
    let restored: ConversationEvent =
        serde_json::from_value(value).expect("the record should deserialize");
    assert_eq!(restored, user);
}

#[test]
fn every_event_kind_keeps_its_stable_discriminator() {
    let conversation_id = ConversationId::new();
    let id = ConversationEventId::new();
    let tools = ToolsetDefinition::try_new(vec![tool_definition("shell")])
        .expect("the toolset definition should be valid");
    let events = [
        (
            ConversationEventPayload::TurnStart(TurnStart::new(None, id)),
            "turn_start",
        ),
        (
            ConversationEventPayload::TurnEnd(
                TurnEnd::new(id, TurnOutcome::Succeeded).expect("the turn end should be valid"),
            ),
            "turn_end",
        ),
        (
            ConversationEventPayload::ModelRequest(
                ModelRequest::new(id, source(), id, Vec::new(), None, None)
                    .expect("the model request should be valid"),
            ),
            "model_request",
        ),
        (
            ConversationEventPayload::ModelResponse(
                ModelResponse::new(
                    id,
                    Vec::new(),
                    ModelOutcome::Succeeded,
                    ModelContinuation::Complete,
                    None,
                )
                .expect("the model response should be valid"),
            ),
            "model_response",
        ),
        (
            ConversationEventPayload::AssistantResponse(
                AssistantResponse::new(id, "Hello.".to_owned())
                    .expect("the assistant response should be valid"),
            ),
            "assistant_response",
        ),
        (
            ConversationEventPayload::ToolRequest(
                ToolRequest::try_new(
                    id,
                    ToolName::from_str("shell").expect("the tool name should be valid"),
                    json!({ "command": "pwd" }),
                    None,
                )
                .expect("the tool request should be valid"),
            ),
            "tool_request",
        ),
        (
            ConversationEventPayload::ToolResponse(ToolResponse::new(
                id,
                ToolOutcome::succeeded(json!({ "ok": true })),
            )),
            "tool_response",
        ),
        (
            ConversationEventPayload::ModelSpecificEvent(
                ModelSpecificEvent::new(
                    id,
                    "reasoning".to_owned(),
                    1,
                    json!({}),
                    Some("Thinking.".to_owned()),
                )
                .expect("the model specific event should be valid"),
            ),
            "model_specific_event",
        ),
        (
            ConversationEventPayload::Automation(
                Automation::new("auto".to_owned()).expect("the automation should be valid"),
            ),
            "automation",
        ),
        (
            ConversationEventPayload::Context(
                Context::try_new(
                    "workspace".to_owned(),
                    "tog.workspace".to_owned(),
                    json!({}),
                )
                .expect("the context should be valid"),
            ),
            "context",
        ),
        (
            ConversationEventPayload::Instructions(instruction_set(vec![instruction(
                "cli",
                "Be concise.",
            )])),
            "instructions",
        ),
        (
            ConversationEventPayload::Observation(observation(
                "cli.working_directory",
                "/home/mark/projects/health-log",
            )),
            "observation",
        ),
        (
            ConversationEventPayload::ObservationRemoved(ObservationRemoval::new(
                ObservationSource::try_new("cli.working_directory".to_owned())
                    .expect("the observation source should be valid"),
            )),
            "observation_removed",
        ),
        (ConversationEventPayload::Tools(tools), "tools"),
    ];

    for (payload, expected_type) in events {
        let value = serde_json::to_value(record(conversation_id, payload))
            .expect("the record should serialize");
        assert_eq!(
            value["type"], expected_type,
            "the {expected_type} event should keep its discriminator"
        );
    }
}

#[test]
fn a_complete_event_keeps_its_identity_across_serialization() {
    let conversation_id = ConversationId::new();
    let event = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::Context(
            Context::try_new(
                "workspace".to_owned(),
                "tog.workspace".to_owned(),
                json!({}),
            )
            .expect("the context should be valid"),
        ),
    );

    let value = serde_json::to_value(&event).expect("the event should serialize");
    let restored: ConversationEvent =
        serde_json::from_value(value).expect("the event should deserialize");
    assert_eq!(restored.id(), event.id());
    assert_eq!(restored.conversation_id(), conversation_id);
    assert_eq!(restored.timestamp(), event.timestamp());
    assert_eq!(restored.payload(), event.payload());
}

#[test]
fn a_named_typed_context_round_trips_with_resolved_defaults() {
    let context = Context::try_new(
        String::new(),
        "tog.workspace".to_owned(),
        json!({ "note": "x" }),
    )
    .expect("the context should be valid");
    assert_eq!(
        context.name(),
        "tog.workspace",
        "the name defaults to the type"
    );
    assert_eq!(context.context_type(), "tog.workspace");

    let value = serde_json::to_value(&context).expect("the context should serialize");
    assert_eq!(value["name"], "tog.workspace");
    assert_eq!(value["context_type"], "tog.workspace");
    let restored: Context = serde_json::from_value(value).expect("the context should deserialize");
    assert_eq!(restored, context);

    let string_context = Context::try_new(String::new(), String::new(), json!("text"))
        .expect("the context should be valid");
    assert_eq!(string_context.context_type(), "string");
    assert_eq!(string_context.name(), "string");
    let value = serde_json::to_value(&string_context).expect("the string context should serialize");
    assert_eq!(value["context_type"], "string");
}

#[test]
fn context_explicit_names_distinguish_repeated_types() {
    let workspace_ctx = Context::try_new(
        "source".to_owned(),
        "extole.client".to_owned(),
        json!({ "client_id": "a" }),
    )
    .expect("the context should be valid");
    assert_eq!(workspace_ctx.name(), "source");
    assert_eq!(workspace_ctx.context_type(), "extole.client");
}

#[test]
fn a_tools_event_persists_full_definitions() {
    let conversation_id = ConversationId::new();
    let tools =
        ToolsetDefinition::try_new(vec![tool_definition("shell"), tool_definition("search")])
            .expect("the toolset definition should be valid");
    let event = record(
        conversation_id,
        ConversationEventPayload::Tools(tools.clone()),
    );

    let value = serde_json::to_value(&event).expect("the tools event should serialize");
    assert_eq!(value["type"], "tools");
    assert_eq!(value["version"], tools.version().as_str());
    assert_eq!(value["tools"][0]["name"], "shell");
    assert_eq!(value["tools"][0]["inputSchema"]["type"], "object");
    let restored: ConversationEvent =
        serde_json::from_value(value).expect("the tools event should deserialize");
    assert_eq!(restored, event);
    assert!(matches!(
        restored.payload(),
        ConversationEventPayload::Tools(restored_tools) if restored_tools == &tools
    ));
}

#[test]
fn user_content_must_not_be_empty() {
    assert_eq!(User::new(Vec::new()), Err(InvalidUser::EmptyContent));
}

#[test]
fn a_model_specific_event_round_trips_its_payload_version_and_message() {
    let event = ModelSpecificEvent::new(
        ConversationEventId::new(),
        "reasoning".to_owned(),
        2,
        json!({ "native": "kept" }),
        Some("Thinking.".to_owned()),
    )
    .expect("the model specific event should be valid");

    let restored: ModelSpecificEvent =
        serde_json::from_value(serde_json::to_value(&event).expect("the event should serialize"))
            .expect("the event should deserialize");
    assert_eq!(restored, event);
    assert_eq!(restored.provider_payload_version(), 2);
    assert_eq!(restored.message(), Some("Thinking."));
}

#[test]
fn a_model_specific_event_accepts_a_whitespace_only_message() {
    let event = ModelSpecificEvent::new(
        ConversationEventId::new(),
        "content_delta".to_owned(),
        1,
        json!({}),
        Some(" ".to_owned()),
    )
    .expect("a whitespace-only message should be valid");

    assert_eq!(event.message(), Some(" "));
}

#[test]
fn a_model_specific_event_rejects_an_empty_message() {
    let error = ModelSpecificEvent::new(
        ConversationEventId::new(),
        "content_delta".to_owned(),
        1,
        json!({}),
        Some(String::new()),
    )
    .expect_err("an empty message should be rejected");

    assert_eq!(error, InvalidModelSpecificEvent::EmptyMessage);
}

#[test]
fn a_model_specific_event_declares_its_own_persistence() {
    let durable = ModelSpecificEvent::new(
        ConversationEventId::new(),
        "reasoning".to_owned(),
        1,
        json!({}),
        Some("Thinking.".to_owned()),
    )
    .expect("the specific event should be valid");
    let unpersisted = ModelSpecificEvent::new_unpersisted(
        ConversationEventId::new(),
        "content_delta".to_owned(),
        1,
        json!({}),
        Some("Hello".to_owned()),
    )
    .expect("the specific event should be valid");

    assert_eq!(durable.persistence(), ConversationEventPersistence::Durable);
    assert_eq!(
        unpersisted.persistence(),
        ConversationEventPersistence::Unpersisted
    );
}

#[test]
fn a_conversation_event_exposes_its_persistence() {
    let conversation_id = ConversationId::new();
    let unpersisted = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::ModelSpecificEvent(
            ModelSpecificEvent::new_unpersisted(
                ConversationEventId::new(),
                "content_delta".to_owned(),
                1,
                json!({}),
                Some("Hello".to_owned()),
            )
            .expect("the specific event should be valid"),
        ),
    );
    let assistant = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::AssistantResponse(
            AssistantResponse::new(ConversationEventId::new(), "Hello.".to_owned())
                .expect("the assistant response should be valid"),
        ),
    );

    assert_eq!(
        unpersisted.persistence(),
        ConversationEventPersistence::Unpersisted
    );
    assert_eq!(
        assistant.persistence(),
        ConversationEventPersistence::Durable,
        "non model-specific payloads are always durable"
    );
}

#[test]
fn an_unpersisted_conversation_event_keeps_its_persistence_across_serialization() {
    let conversation_id = ConversationId::new();
    let event = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::ModelSpecificEvent(
            ModelSpecificEvent::new_unpersisted(
                ConversationEventId::new(),
                "content_delta".to_owned(),
                1,
                json!({}),
                Some("Hello".to_owned()),
            )
            .expect("the specific event should be valid"),
        ),
    );

    let restored: ConversationEvent =
        serde_json::from_value(serde_json::to_value(&event).expect("the event should serialize"))
            .expect("the event should deserialize");

    assert_eq!(
        restored.persistence(),
        ConversationEventPersistence::Unpersisted,
        "the unpersisted policy must survive serialization"
    );
    assert_eq!(restored.payload(), event.payload());
}

#[test]
fn a_model_specific_event_without_a_persistence_field_defaults_to_durable() {
    let event = ModelSpecificEvent::new(
        ConversationEventId::new(),
        "reasoning".to_owned(),
        1,
        json!({}),
        Some("Thinking.".to_owned()),
    )
    .expect("the specific event should be valid");

    let value = serde_json::to_value(&event).expect("the event should serialize");
    let mut value_without_persistence = value
        .as_object()
        .expect("the event should serialize to an object")
        .clone();
    value_without_persistence.remove("persistence");

    let restored: ModelSpecificEvent =
        serde_json::from_value(serde_json::Value::Object(value_without_persistence))
            .expect("an event without a persistence field should deserialize");

    assert_eq!(
        restored.persistence(),
        ConversationEventPersistence::Durable
    );
}

#[test]
fn automation_round_trips_its_content() {
    let automation =
        Automation::new("an observed event".to_owned()).expect("the automation should be valid");
    let restored: Automation = serde_json::from_value(
        serde_json::to_value(&automation).expect("the event should serialize"),
    )
    .expect("the event should deserialize");
    assert_eq!(restored, automation);
    assert_eq!(restored.content(), "an observed event");
}

#[test]
fn an_operation_failure_round_trips_and_exposes_its_retry_guidance() {
    let failure = OperationFailure::try_new(
        FailureCategory::TimedOut,
        "the shell command timed out".to_owned(),
        Some(json!({ "timeout_seconds": 1 })),
    )
    .expect("the failure should be valid");

    let restored: OperationFailure = serde_json::from_value(
        serde_json::to_value(&failure).expect("the failure should serialize"),
    )
    .expect("the failure should deserialize");
    assert_eq!(restored, failure);
    assert_eq!(restored.category(), FailureCategory::TimedOut);
    assert!(restored.retryable());
}

#[test]
fn event_payloads_describe_themselves_concisely() {
    let id = ConversationEventId::new();
    let tools = ToolsetDefinition::try_new(vec![tool_definition("shell")])
        .expect("the toolset definition should be valid");
    let tools_description = format!("tools v{}: shell", tools.version());
    let cases = [
        (
            ConversationEventPayload::User(
                User::new(vec![UserContent::Text("test 123".to_owned())])
                    .expect("the user event should be valid"),
            ),
            "user test 123".to_owned(),
        ),
        (
            ConversationEventPayload::TurnStart(TurnStart::new(None, id)),
            format!("turn_start input through {id}"),
        ),
        (
            ConversationEventPayload::TurnEnd(
                TurnEnd::new(id, TurnOutcome::Succeeded).expect("the turn end should be valid"),
            ),
            "turn_end succeeded".to_owned(),
        ),
        (
            ConversationEventPayload::AssistantResponse(
                AssistantResponse::new(id, "Hello, world.".to_owned())
                    .expect("the assistant response should be valid"),
            ),
            "assistant_response Hello, world.".to_owned(),
        ),
        (
            ConversationEventPayload::ToolRequest(
                ToolRequest::try_new(
                    id,
                    ToolName::from_str("shell").expect("the tool name should be valid"),
                    json!({ "command": "echo \"test 123\"" }),
                    None,
                )
                .expect("the tool request should be valid"),
            ),
            r#"tool_request shell({"command":"echo \"test 123\""})"#.to_owned(),
        ),
        (
            ConversationEventPayload::ToolResponse(ToolResponse::new(
                id,
                ToolOutcome::succeeded(json!({ "ok": true })),
            )),
            r#"tool_response {"ok":true}"#.to_owned(),
        ),
        (
            ConversationEventPayload::ModelRequest(
                ModelRequest::new(id, source(), id, Vec::new(), None, None)
                    .expect("the model request should be valid"),
            ),
            format!("model_request test/test-model input through {id}"),
        ),
        (
            ConversationEventPayload::ModelResponse(
                ModelResponse::new(
                    id,
                    Vec::new(),
                    ModelOutcome::Succeeded,
                    ModelContinuation::Complete,
                    None,
                )
                .expect("the model response should be valid"),
            ),
            "model_response succeeded complete with 0 outputs".to_owned(),
        ),
        (
            ConversationEventPayload::ModelSpecificEvent(
                ModelSpecificEvent::new(
                    id,
                    "reasoning".to_owned(),
                    1,
                    json!({}),
                    Some("Thinking.".to_owned()),
                )
                .expect("the model specific event should be valid"),
            ),
            "model_specific_event reasoning: Thinking.".to_owned(),
        ),
        (
            ConversationEventPayload::Automation(
                Automation::new("auto".to_owned()).expect("the automation should be valid"),
            ),
            "automation auto".to_owned(),
        ),
        (
            ConversationEventPayload::Context(
                Context::try_new(
                    "workspace".to_owned(),
                    "tog.workspace".to_owned(),
                    json!({}),
                )
                .expect("the context should be valid"),
            ),
            "context workspace (tog.workspace)".to_owned(),
        ),
        (
            ConversationEventPayload::Instructions(instruction_set(vec![instruction(
                "cli",
                "Be concise.",
            )])),
            "instructions cli".to_owned(),
        ),
        (
            ConversationEventPayload::Observation(observation(
                "cli.working_directory",
                "/home/mark/projects/health-log",
            )),
            "observation cli.working_directory".to_owned(),
        ),
        (
            ConversationEventPayload::ObservationRemoved(ObservationRemoval::new(
                ObservationSource::try_new("cli.working_directory".to_owned())
                    .expect("the observation source should be valid"),
            )),
            "observation_removed cli.working_directory".to_owned(),
        ),
        (ConversationEventPayload::Tools(tools), tools_description),
    ];

    for (payload, expected) in cases {
        assert_eq!(payload.describe(), expected);
    }
}

#[test]
fn failed_event_payloads_describe_their_failure() {
    let id = ConversationEventId::new();
    let failure = OperationFailure::try_new(
        FailureCategory::TimedOut,
        "the shell command timed out".to_owned(),
        None,
    )
    .expect("the failure should be valid");

    let cases: [(&str, String); 3] = [
        (
            "turn_end",
            ConversationEventPayload::TurnEnd(
                TurnEnd::new(
                    id,
                    TurnOutcome::Failed {
                        failure: failure.clone(),
                    },
                )
                .expect("the turn end should be valid"),
            )
            .describe(),
        ),
        (
            "model_response",
            ConversationEventPayload::ModelResponse(
                ModelResponse::new(
                    id,
                    Vec::new(),
                    ModelOutcome::Failed {
                        failure: failure.clone(),
                    },
                    ModelContinuation::Complete,
                    None,
                )
                .expect("the model response should be valid"),
            )
            .describe(),
        ),
        (
            "tool_response",
            ConversationEventPayload::ToolResponse(ToolResponse::new(
                id,
                ToolOutcome::Failed {
                    failure: failure.clone(),
                },
            ))
            .describe(),
        ),
    ];

    for (kind, description) in cases {
        let expected = if kind == "model_response" {
            "model_response failed complete: the shell command timed out".to_owned()
        } else {
            format!("{kind} failed: the shell command timed out")
        };
        assert_eq!(description, expected);
    }
}

#[test]
fn a_model_response_round_trips_its_outcome_and_continuation_every_time() {
    let id = ConversationEventId::new();
    let completed = ModelResponse::new(
        id,
        Vec::new(),
        ModelOutcome::Succeeded,
        ModelContinuation::Complete,
        None,
    )
    .expect("the completed response should be valid");
    let continuing = ModelResponse::new(
        id,
        Vec::new(),
        ModelOutcome::Succeeded,
        ModelContinuation::Continue,
        None,
    )
    .expect("the continuing response should be valid");
    let failed = ModelResponse::new(
        id,
        Vec::new(),
        ModelOutcome::Failed {
            failure: OperationFailure::try_new(
                FailureCategory::ProviderFailure,
                "the model failed".to_owned(),
                None,
            )
            .expect("the failure should be valid"),
        },
        ModelContinuation::Complete,
        None,
    )
    .expect("the failed response should be valid");

    let completed_value = serde_json::to_value(&completed).expect("the response should serialize");
    assert_eq!(completed_value["continuation"]["type"], "complete");
    let restored: ModelResponse =
        serde_json::from_value(completed_value).expect("the completed response should deserialize");
    assert_eq!(restored, completed);
    assert_eq!(restored.continuation(), ModelContinuation::Complete);

    let continuing_value =
        serde_json::to_value(&continuing).expect("the response should serialize");
    assert_eq!(continuing_value["continuation"]["type"], "continue");
    let restored: ModelResponse = serde_json::from_value(continuing_value)
        .expect("the continuing response should deserialize");
    assert_eq!(restored.continuation(), ModelContinuation::Continue);

    let failed_value = serde_json::to_value(&failed).expect("the response should serialize");
    assert_eq!(
        failed_value["continuation"]["type"], "complete",
        "a failed response still records its continuation"
    );
    let restored: ModelResponse =
        serde_json::from_value(failed_value).expect("the failed response should deserialize");
    assert_eq!(restored, failed);
    assert_eq!(restored.continuation(), ModelContinuation::Complete);

    assert_eq!(completed.describe(), "succeeded complete with 0 outputs");
    assert_eq!(continuing.describe(), "succeeded continue with 0 outputs");
    assert_eq!(failed.describe(), "failed complete: the model failed");
}

#[test]
fn a_failed_model_response_may_also_request_continuation() {
    let id = ConversationEventId::new();
    let failed_continuing = ModelResponse::new(
        id,
        Vec::new(),
        ModelOutcome::Failed {
            failure: OperationFailure::try_new(
                FailureCategory::RateLimited,
                "the model rate-limited the attempt".to_owned(),
                None,
            )
            .expect("the failure should be valid"),
        },
        ModelContinuation::Continue,
        None,
    )
    .expect("a failed response may request continuation");

    assert_eq!(
        failed_continuing.continuation(),
        ModelContinuation::Continue
    );
    assert_eq!(
        failed_continuing.describe(),
        "failed continue: the model rate-limited the attempt"
    );
}

#[test]
fn multiline_text_payloads_describe_as_one_line() {
    let id = ConversationEventId::new();
    let user = ConversationEventPayload::User(
        User::new(vec![UserContent::Text("line one\n\nline two".to_owned())])
            .expect("the user event should be valid"),
    );
    let assistant = ConversationEventPayload::AssistantResponse(
        AssistantResponse::new(id, "first line\nsecond line".to_owned())
            .expect("the assistant response should be valid"),
    );

    assert_eq!(user.describe(), "user line one line two");
    assert_eq!(
        assistant.describe(),
        "assistant_response first line second line"
    );
}

#[test]
fn a_tool_request_keeps_its_provider_call_identifier_as_opaque_data() {
    let request = ToolRequest::try_new(
        ConversationEventId::new(),
        ToolName::from_str("shell").expect("the tool name should be valid"),
        json!({ "command": "pwd" }),
        Some(
            ModelData::new(
                [("call_id".to_owned(), json!("call_native"))]
                    .into_iter()
                    .collect(),
            )
            .expect("the model data should be valid"),
        ),
    )
    .expect("the tool request should be valid");

    let restored: ToolRequest = serde_json::from_value(
        serde_json::to_value(&request).expect("the request should serialize"),
    )
    .expect("the request should deserialize");
    assert_eq!(restored, request);
    assert_eq!(
        restored
            .data()
            .expect("the data should be present")
            .content()["call_id"],
        "call_native"
    );
}

#[test]
fn usage_round_trips_independently_optional_attributes() {
    let usage = Usage::try_new(
        Some(100),
        Some(50),
        Some(150),
        Some(10),
        Some(5),
        Some(20),
        Some(0.001234),
    )
    .expect("the usage should be valid");

    let restored: Usage =
        serde_json::from_value(serde_json::to_value(&usage).expect("the usage should serialize"))
            .expect("the usage should deserialize");
    assert_eq!(restored, usage);
    assert_eq!(restored.input_tokens(), Some(100));
    assert_eq!(restored.output_tokens(), Some(50));
    assert_eq!(restored.total_tokens(), Some(150));
    assert_eq!(restored.cache_read_input_tokens(), Some(10));
    assert_eq!(restored.cache_write_input_tokens(), Some(5));
    assert_eq!(restored.reasoning_output_tokens(), Some(20));
    assert_eq!(restored.cost_usd(), Some(0.001234));
}

#[test]
fn usage_keeps_missing_values_unknown_rather_than_zero() {
    let usage = Usage::new(100, 50);

    assert_eq!(usage.total_tokens(), None);
    assert_eq!(usage.cache_read_input_tokens(), None);
    assert_eq!(usage.cache_write_input_tokens(), None);
    assert_eq!(usage.reasoning_output_tokens(), None);
    assert_eq!(usage.cost_usd(), None);
    assert_eq!(
        serde_json::to_value(&usage).expect("the usage should serialize"),
        json!({ "input_tokens": 100, "output_tokens": 50 })
    );
}

#[test]
fn usage_rejects_an_inconsistent_provider_report() {
    assert_eq!(
        Usage::try_new(Some(100), Some(50), Some(160), None, None, None, None),
        Err(InvalidUsage::TotalTokensMismatch)
    );
    assert_eq!(
        Usage::try_new(Some(10), None, None, Some(11), None, None, None),
        Err(InvalidUsage::CacheTokensExceedInput)
    );
    assert_eq!(
        Usage::try_new(Some(10), None, None, Some(6), Some(5), None, None),
        Err(InvalidUsage::CacheTokensExceedInput)
    );
    assert_eq!(
        Usage::try_new(None, Some(10), None, None, None, Some(11), None),
        Err(InvalidUsage::ReasoningTokensExceedOutput)
    );
    assert_eq!(
        Usage::try_new(None, None, None, None, None, None, Some(-1.0)),
        Err(InvalidUsage::CostMustBeNonNegative)
    );
    assert!(matches!(
        Usage::try_new(None, None, None, None, None, None, Some(f64::NAN)),
        Err(InvalidUsage::CostMustBeNonNegative)
    ));
}

#[test]
fn an_instruction_round_trips_source_and_content() {
    let instruction = instruction("cli", "Be concise.");

    let value = serde_json::to_value(&instruction).expect("the instruction should serialize");
    assert_eq!(value["source"], "cli");
    assert_eq!(value["content"], "Be concise.");
    assert!(
        value.get("instruction_id").is_none(),
        "the source is the instruction's only identity"
    );
    let restored: Instruction =
        serde_json::from_value(value).expect("the instruction should deserialize");
    assert_eq!(restored, instruction);
    assert_eq!(restored.source(), "cli");
    assert_eq!(restored.content(), "Be concise.");
}

#[test]
fn an_instruction_rejects_an_empty_source() {
    assert_eq!(
        Instruction::try_new(String::new(), "Be concise.".to_owned()),
        Err(InvalidInstruction::EmptySource)
    );
    assert_eq!(
        Instruction::try_new("   ".to_owned(), "Be concise.".to_owned()),
        Err(InvalidInstruction::EmptySource)
    );
}

#[test]
fn an_instruction_source_normalizes_surrounding_whitespace() {
    let instruction = instruction("  cli  ", "Be concise.");
    assert_eq!(instruction.source(), "cli");
}

#[test]
fn a_deserialized_instruction_with_an_empty_source_is_rejected() {
    let error = serde_json::from_value::<Instruction>(json!({
        "source": "   ",
        "content": "Be concise."
    }))
    .expect_err("an empty source must be rejected on deserialization");

    assert!(
        error
            .to_string()
            .contains("instruction source must not be empty"),
        "the rejection must identify the source, was: {error}"
    );
}

#[test]
fn a_deserialized_instruction_normalizes_its_source() {
    let restored: Instruction = serde_json::from_value(json!({
        "source": "  cli  ",
        "content": "Be concise."
    }))
    .expect("a valid instruction should deserialize");

    assert_eq!(
        restored.source(),
        "cli",
        "surrounding whitespace must be trimmed during deserialization"
    );
}

#[test]
fn an_instruction_rejects_empty_content() {
    assert_eq!(
        Instruction::try_new("cli".to_owned(), String::new()),
        Err(InvalidInstruction::EmptyContent)
    );
    assert_eq!(
        Instruction::try_new("cli".to_owned(), "   ".to_owned()),
        Err(InvalidInstruction::EmptyContent)
    );
}

#[test]
fn an_instruction_set_round_trips_its_instructions() {
    let instruction_set = instruction_set(vec![
        instruction("cli", "Be concise."),
        instruction("file:AGENTS.md", "Follow the guidelines."),
    ]);

    let value = serde_json::to_value(&instruction_set).expect("the set should serialize");
    assert_eq!(value["instructions"][0]["source"], "cli");
    assert_eq!(value["instructions"][1]["source"], "file:AGENTS.md");
    let restored: InstructionSet =
        serde_json::from_value(value).expect("the set should deserialize");
    assert_eq!(restored, instruction_set);
    assert_eq!(restored.instructions().len(), 2);
}

#[test]
fn an_instruction_set_rejects_duplicate_sources() {
    assert_eq!(
        InstructionSet::try_new(vec![
            instruction("cli", "Be concise."),
            instruction("cli", "Revised."),
        ]),
        Err(InvalidInstructionSet::DuplicateSource {
            source: "cli".to_owned(),
        })
    );
}

#[test]
fn a_deserialized_instruction_set_rejects_duplicate_sources() {
    let error = serde_json::from_value::<InstructionSet>(json!({
        "instructions": [
            { "source": "cli", "content": "Be concise." },
            { "source": "cli", "content": "Revised." }
        ]
    }))
    .expect_err("a duplicate source must be rejected on deserialization");

    assert!(
        error
            .to_string()
            .contains("instruction set repeats the source cli"),
        "the rejection must identify the source, was: {error}"
    );
}

#[test]
fn an_empty_instruction_set_is_valid_and_round_trips() {
    let instruction_set = instruction_set(Vec::new());
    assert!(instruction_set.instructions().is_empty());

    let restored: InstructionSet = serde_json::from_value(
        serde_json::to_value(&instruction_set).expect("the set should serialize"),
    )
    .expect("an empty set should deserialize");
    assert_eq!(restored, instruction_set);
    assert!(restored.instructions().is_empty());
}

#[test]
fn instruction_sets_compare_equal_only_when_their_order_matches() {
    let quoted = instruction("cli", "Be concise.");
    let guidance = instruction("file:AGENTS.md", "Follow the guidelines.");
    let in_load_order = instruction_set(vec![quoted.clone(), guidance.clone()]);
    let same_order = instruction_set(vec![quoted, guidance]);
    let reversed = instruction_set(vec![
        instruction("file:AGENTS.md", "Follow the guidelines."),
        instruction("cli", "Be concise."),
    ]);

    assert_eq!(in_load_order, same_order);
    assert_ne!(
        in_load_order, reversed,
        "ordering must participate in instruction set equality"
    );
}

#[test]
fn an_instructions_event_round_trips_its_set() {
    let conversation_id = ConversationId::new();
    let event = record(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set(vec![
            instruction("cli", "Be concise."),
            instruction("file:AGENTS.md", "Follow the guidelines."),
        ])),
    );

    let value = serde_json::to_value(&event).expect("the event should serialize");
    assert_eq!(value["type"], "instructions");
    assert_eq!(value["instructions"][0]["source"], "cli");
    assert_eq!(value["instructions"][1]["source"], "file:AGENTS.md");
    let restored: ConversationEvent =
        serde_json::from_value(value).expect("the event should deserialize");
    assert_eq!(restored, event);
    assert_eq!(
        restored.id(),
        event.id(),
        "the event identity must survive round-trip"
    );
}

#[test]
fn a_model_response_rejects_usage_that_fails_reconstruction_validation() {
    let id = ConversationEventId::new();
    let value = json!({
        "model_request_id": id.to_string(),
        "output_event_ids": [],
        "outcome": { "type": "succeeded" },
        "continuation": { "type": "complete" },
        "usage": { "input_tokens": 100, "output_tokens": 50, "total_tokens": 160 }
    });
    let restored: ModelResponse =
        serde_json::from_value(value).expect("the response should deserialize");

    assert!(matches!(
        restored.ensure_valid(),
        Err(InvalidModelResponse::Usage(
            InvalidUsage::TotalTokensMismatch
        ))
    ));
}

#[test]
fn an_observation_round_trips_source_and_content() {
    let observation = observation("cli.working_directory", "/home/mark/projects/health-log");

    let value = serde_json::to_value(&observation).expect("the observation should serialize");
    assert_eq!(value["source"], "cli.working_directory");
    assert_eq!(value["content"], "/home/mark/projects/health-log");
    let restored: Observation =
        serde_json::from_value(value).expect("the observation should deserialize");
    assert_eq!(restored, observation);
    assert_eq!(restored.source().as_str(), "cli.working_directory");
    assert_eq!(restored.content(), "/home/mark/projects/health-log");
}

#[test]
fn an_observation_rejects_empty_content() {
    assert_eq!(
        Observation::try_new(
            ObservationSource::try_new("cli.working_directory".to_owned())
                .expect("the observation source should be valid"),
            String::new(),
        ),
        Err(InvalidObservation::EmptyContent)
    );
    assert_eq!(
        Observation::try_new(
            ObservationSource::try_new("cli.working_directory".to_owned())
                .expect("the observation source should be valid"),
            "   ".to_owned(),
        ),
        Err(InvalidObservation::EmptyContent)
    );
}

#[test]
fn an_observation_source_rejects_an_empty_value() {
    assert_eq!(
        ObservationSource::try_new(String::new()),
        Err(InvalidObservationSource::Empty)
    );
    assert_eq!(
        ObservationSource::try_new("   ".to_owned()),
        Err(InvalidObservationSource::Empty)
    );
}

#[test]
fn an_observation_source_normalizes_surrounding_whitespace() {
    let source = ObservationSource::try_new("  cli.working_directory  ".to_owned())
        .expect("the source should be valid");
    assert_eq!(source.as_str(), "cli.working_directory");
}

#[test]
fn an_observation_removal_round_trips_its_source() {
    let removal = ObservationRemoval::new(
        ObservationSource::try_new("cli.working_directory".to_owned())
            .expect("the observation source should be valid"),
    );

    let value = serde_json::to_value(&removal).expect("the removal should serialize");
    assert_eq!(value["source"], "cli.working_directory");
    let restored: ObservationRemoval =
        serde_json::from_value(value).expect("the removal should deserialize");
    assert_eq!(restored, removal);
    assert_eq!(restored.source().as_str(), "cli.working_directory");
}
