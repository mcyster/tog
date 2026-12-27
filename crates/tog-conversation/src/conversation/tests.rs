use std::str::FromStr;

use schemars::json_schema;
use serde_json::json;

use super::history::InvalidConversation;
use super::{
    Conversation, ConversationHistory, ConversationId, ConversationView, ConversationViewError,
};
use crate::conversation::{
    AssistantResponse, Context, ConversationEvent, ConversationEventId, ConversationEventPayload,
    Instruction, InstructionId, InstructionUnset, ModelContinuation, ModelId, ModelOutcome,
    ModelRequest, ModelResponse, ModelSource, ModelSpecificEvent, ProviderId, ToolOutcome,
    ToolRequest, ToolResponse, TurnEnd, TurnOutcome, TurnStart, User, UserContent,
};
use tog_tool::{FailureCategory, OperationFailure, ToolDefinition, ToolName, ToolsetDefinition};

fn tool_definition(name: &str) -> ToolDefinition {
    ToolDefinition::try_new(
        ToolName::try_new(name.to_owned()).expect("the tool name should be valid"),
        Some("Run something.".to_owned()),
        json_schema!({ "type": "object" }),
        Some(json_schema!({ "type": "object" })),
    )
    .expect("the tool definition should be valid")
}

fn record(conversation_id: ConversationId, content: ConversationEventPayload) -> ConversationEvent {
    ConversationEvent::new(conversation_id, content)
}

fn user_event(conversation_id: ConversationId, content: &str) -> ConversationEvent {
    record(
        conversation_id,
        ConversationEventPayload::User(
            User::new(vec![UserContent::Text(content.to_owned())])
                .expect("the user event should be valid"),
        ),
    )
}

fn toolset_event(conversation_id: ConversationId, tools: Vec<ToolDefinition>) -> ConversationEvent {
    let toolset_definition =
        ToolsetDefinition::try_new(tools).expect("the toolset definition should be valid");
    record(
        conversation_id,
        ConversationEventPayload::Tools(toolset_definition),
    )
}

fn instruction(id: &str, source: &str, content: &str) -> Instruction {
    Instruction::try_new(
        InstructionId::try_new(id.to_owned()).expect("the instruction id should be valid"),
        source.to_owned(),
        content.to_owned(),
    )
    .expect("the instruction should be valid")
}

fn instruction_set_event(
    conversation_id: ConversationId,
    id: &str,
    source: &str,
    content: &str,
) -> ConversationEvent {
    record(
        conversation_id,
        ConversationEventPayload::InstructionSet(instruction(id, source, content)),
    )
}

fn instruction_unset_event(conversation_id: ConversationId, id: &str) -> ConversationEvent {
    record(
        conversation_id,
        ConversationEventPayload::InstructionUnset(InstructionUnset::new(
            InstructionId::try_new(id.to_owned()).expect("the instruction id should be valid"),
        )),
    )
}

fn source() -> ModelSource {
    ModelSource::new(
        ProviderId::from_str("test").expect("the provider should be valid"),
        ModelId::from_str("test-model").expect("the model should be valid"),
    )
}

fn complete(
    conversation_id: ConversationId,
    content: ConversationEventPayload,
) -> ConversationEvent {
    ConversationEvent::new(conversation_id, content)
}

fn turn_then_request(conversation_id: ConversationId) -> (ConversationEvent, ConversationEvent) {
    let user = user_event(conversation_id, "Test prompt");
    let turn_start = complete(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(Some(user.id()), user.id())),
    );
    let request = complete(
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
    (turn_start, request)
}

#[test]
fn conversation_requires_an_event() {
    assert_eq!(
        ConversationHistory::from_events(Vec::new()),
        Err(InvalidConversation::Empty)
    );
}

#[test]
fn conversation_rejects_mixed_conversation_ids() {
    let first_conversation_id = ConversationId::new();
    let second_conversation_id = ConversationId::new();

    let result = ConversationHistory::from_events(vec![
        user_event(first_conversation_id, "first"),
        user_event(second_conversation_id, "second"),
    ]);

    assert_eq!(
        result,
        Err(InvalidConversation::MixedConversationIds {
            expected: first_conversation_id,
            found: second_conversation_id,
        })
    );
}

#[test]
fn conversation_rejects_duplicate_event_ids() {
    let conversation_id = ConversationId::new();
    let first = user_event(conversation_id, "first");

    let result = ConversationHistory::from_events(vec![first.clone(), first.clone()]);

    assert_eq!(
        result,
        Err(InvalidConversation::DuplicateEventId {
            event_id: first.id(),
        })
    );
}

#[test]
fn conversation_exposes_its_id_and_ordered_events() {
    let conversation_id = ConversationId::new();

    let conversation = ConversationHistory::from_events(vec![
        user_event(conversation_id, "first"),
        user_event(conversation_id, "second"),
    ])
    .expect("the conversation should be valid");

    assert_eq!(conversation.id(), conversation_id);
    assert_eq!(conversation.events().len(), 2);
    assert_eq!(conversation.events()[0].id(), conversation.events()[0].id());
    assert_ne!(conversation.events()[1].id(), conversation.events()[0].id());
}

#[test]
fn conversation_rejects_an_event_from_another_conversation() {
    let conversation_id = ConversationId::new();
    let other_conversation_id = ConversationId::new();

    let events = vec![
        user_event(conversation_id, "first"),
        record(
            other_conversation_id,
            ConversationEventPayload::User(
                User::new(vec![UserContent::Text("other".to_owned())])
                    .expect("the user event should be valid"),
            ),
        ),
    ];

    let result = ConversationHistory::from_events(events);
    assert!(matches!(
        result,
        Err(InvalidConversation::MixedConversationIds {
            expected,
            found
        }) if expected == conversation_id && found == other_conversation_id
    ));
}

#[test]
fn available_tools_uses_the_latest_declaration() {
    let conversation_id = ConversationId::new();

    let conversation = ConversationHistory::from_events(vec![
        toolset_event(conversation_id, vec![tool_definition("first")]),
        user_event(conversation_id, "second"),
        toolset_event(conversation_id, vec![tool_definition("second")]),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let tools = view.tools().expect("the tools should be declared");
    assert_eq!(tools.tools().len(), 1);
    assert_eq!(tools.tools()[0].name().as_str(), "second");
}

#[test]
fn an_empty_toolset_declaration_removes_all_tools() {
    let conversation_id = ConversationId::new();

    let conversation = ConversationHistory::from_events(vec![
        toolset_event(conversation_id, vec![tool_definition("first")]),
        toolset_event(conversation_id, Vec::new()),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let tools = view
        .tools()
        .expect("the empty tools declaration should exist");
    assert!(tools.tools().is_empty());
}

#[test]
fn a_conversation_without_a_toolset_declaration_has_no_tools() {
    let conversation_id = ConversationId::new();

    let conversation = ConversationHistory::from_events(vec![user_event(conversation_id, "hello")])
        .expect("the conversation should be valid");

    assert!(ConversationView::latest(&conversation).tools().is_none());
}

#[test]
fn a_view_through_a_boundary_bounds_events_and_tools() {
    let conversation_id = ConversationId::new();
    let first_tools = toolset_event(conversation_id, vec![tool_definition("first")]);
    let boundary = first_tools.id();
    let conversation = ConversationHistory::from_events(vec![
        first_tools,
        toolset_event(conversation_id, vec![tool_definition("second")]),
        user_event(conversation_id, "hello"),
    ])
    .expect("the conversation should be valid");

    let bounded = ConversationView::through(&conversation, boundary)
        .expect("the boundary event should exist");
    assert_eq!(bounded.events().len(), 1);
    let tools = bounded.tools().expect("the tools should be declared");
    assert_eq!(tools.tools()[0].name().as_str(), "first");
}

#[test]
fn a_view_through_an_unknown_boundary_is_rejected() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![user_event(conversation_id, "hello")])
        .expect("the conversation should be valid");

    let boundary = ConversationEventId::new();
    assert!(matches!(
        ConversationView::through(&conversation, boundary),
        Err(ConversationViewError(found)) if found == boundary
    ));
}

#[test]
fn effective_instructions_preserve_their_first_set_order() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![
        instruction_set_event(conversation_id, "alpha", "cli", "First."),
        instruction_set_event(conversation_id, "beta", "cli", "Second."),
        instruction_set_event(conversation_id, "gamma", "cli", "Third."),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let identities = view
        .instructions()
        .iter()
        .map(|instruction| instruction.id().as_str())
        .collect::<Vec<_>>();
    assert_eq!(identities, vec!["alpha", "beta", "gamma"]);
}

#[test]
fn setting_an_existing_instruction_replaces_it_in_place() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![
        instruction_set_event(conversation_id, "alpha", "cli", "First."),
        instruction_set_event(conversation_id, "beta", "cli", "Second."),
        instruction_set_event(conversation_id, "alpha", "file:AGENTS.md", "Revised."),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let effective = view
        .instructions()
        .into_iter()
        .map(|instruction| {
            (
                instruction.id().as_str(),
                instruction.source(),
                instruction.content(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        effective,
        vec![
            ("alpha", "file:AGENTS.md", "Revised."),
            ("beta", "cli", "Second."),
        ],
        "replacing an instruction must keep its position"
    );
}

#[test]
fn unsetting_an_instruction_removes_it_from_the_effective_collection() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![
        instruction_set_event(conversation_id, "alpha", "cli", "First."),
        instruction_set_event(conversation_id, "beta", "cli", "Second."),
        instruction_unset_event(conversation_id, "alpha"),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let identities = view
        .instructions()
        .iter()
        .map(|instruction| instruction.id().as_str())
        .collect::<Vec<_>>();
    assert_eq!(identities, vec!["beta"]);
}

#[test]
fn unsetting_an_absent_instruction_is_a_no_op() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![
        instruction_set_event(conversation_id, "alpha", "cli", "First."),
        instruction_unset_event(conversation_id, "absent"),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let identities = view
        .instructions()
        .iter()
        .map(|instruction| instruction.id().as_str())
        .collect::<Vec<_>>();
    assert_eq!(identities, vec!["alpha"]);
}

#[test]
fn re_setting_an_unset_instruction_reappends_it_at_the_end() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![
        instruction_set_event(conversation_id, "alpha", "cli", "First."),
        instruction_set_event(conversation_id, "beta", "cli", "Second."),
        instruction_unset_event(conversation_id, "alpha"),
        instruction_set_event(conversation_id, "alpha", "cli", "Back."),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let identities = view
        .instructions()
        .iter()
        .map(|instruction| instruction.id().as_str())
        .collect::<Vec<_>>();
    assert_eq!(identities, vec!["beta", "alpha"]);
}

#[test]
fn instructions_respect_the_view_boundary() {
    let conversation_id = ConversationId::new();
    let first_set = instruction_set_event(conversation_id, "alpha", "cli", "First.");
    let boundary = first_set.id();
    let conversation = ConversationHistory::from_events(vec![
        first_set,
        instruction_set_event(conversation_id, "beta", "cli", "Second."),
    ])
    .expect("the conversation should be valid");

    let bounded = ConversationView::through(&conversation, boundary)
        .expect("the boundary event should exist");
    let identities = bounded
        .instructions()
        .iter()
        .map(|instruction| instruction.id().as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        identities,
        vec!["alpha"],
        "instructions must respect the view's event boundary"
    );
}

#[test]
fn effective_context_takes_the_latest_value_per_name() {
    let conversation_id = ConversationId::new();
    let first = Context::try_new(
        "workspace".to_owned(),
        "tog.workspace".to_owned(),
        json!({ "path": "/one" }),
    )
    .expect("the first context should be valid");
    let second = Context::try_new(
        "workspace".to_owned(),
        "tog.workspace".to_owned(),
        json!({ "path": "/two" }),
    )
    .expect("the second context should be valid");

    let conversation = ConversationHistory::from_events(vec![
        record(conversation_id, ConversationEventPayload::Context(first)),
        record(conversation_id, ConversationEventPayload::Context(second)),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let effective = view.effective_contexts();
    assert_eq!(effective.len(), 1);
    assert_eq!(effective["workspace"].value(), &json!({ "path": "/two" }));
}

#[test]
fn conversation_rejects_invalid_deserialized_tool_definitions() {
    let conversation_id = ConversationId::new();
    let error = serde_json::from_value::<ConversationEvent>(json!({
        "conversation_id": conversation_id,
        "id": ConversationEventId::new(),
        "timestamp": "2026-08-22T18:42:31.482Z",
        "type": "tools",
        "version": "toolset_test",
        "tools": [{
            "name": "shell",
            "description": "   ",
            "inputSchema": { "type": "object" },
            "outputSchema": { "type": "object" }
        }]
    }))
    .expect_err("an invalid tool definition should be rejected on deserialization");
    assert!(
        error
            .to_string()
            .contains("tool description must not be empty"),
        "the rejection must identify the invalid tool, was: {error}"
    );
}

#[test]
fn conversation_rejects_a_deserialized_instruction_with_an_empty_source() {
    let conversation_id = ConversationId::new();
    let conversation_event: ConversationEvent = serde_json::from_value(json!({
        "conversation_id": conversation_id,
        "id": ConversationEventId::new(),
        "timestamp": "2026-08-22T18:42:31.482Z",
        "type": "instruction_set",
        "instruction_id": "style",
        "source": "   ",
        "content": "Be concise."
    }))
    .expect("derived deserialization should construct the conversation event");

    assert_eq!(
        ConversationHistory::from_events(vec![conversation_event.clone()]),
        Err(InvalidConversation::InvalidEvent {
            event_id: conversation_event.id(),
            reason: "instruction source must not be empty".to_owned(),
        })
    );
}

#[test]
fn conversation_rejects_an_empty_user_event() {
    let conversation_id = ConversationId::new();
    let conversation_event: ConversationEvent = serde_json::from_value(json!({
        "conversation_id": conversation_id,
        "id": ConversationEventId::new(),
        "timestamp": "2026-08-22T18:42:31.482Z",
        "type": "user",
        "content": []
    }))
    .expect("derived deserialization should construct the conversation event");

    assert_eq!(
        ConversationHistory::from_events(vec![conversation_event.clone()]),
        Err(InvalidConversation::InvalidEvent {
            event_id: conversation_event.id(),
            reason: "user content must not be empty".to_owned(),
        })
    );
}

#[test]
fn conversation_rejects_a_model_event_without_its_model_request() {
    let conversation_id = ConversationId::new();
    let assistant = record(
        conversation_id,
        ConversationEventPayload::AssistantResponse(
            AssistantResponse::new(ConversationEventId::new(), "Hello.".to_owned())
                .expect("the assistant response should be valid"),
        ),
    );

    let error = ConversationHistory::from_events(vec![assistant])
        .expect_err("a model event without its request should be rejected");
    assert!(matches!(
        error,
        InvalidConversation::InvalidReference { .. }
    ));
}

#[test]
fn conversation_accepts_references_within_a_turn() {
    let conversation_id = ConversationId::new();
    let user_event = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::User(
            User::new(vec![UserContent::Text("Hello".to_owned())])
                .expect("the user event should be valid"),
        ),
    );
    let user_id = user_event.id();
    let turn_start_event = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(Some(user_id), user_id)),
    );
    let turn_id = turn_start_event.id();
    let request_event = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(turn_id, source(), turn_id, Vec::new(), None, None)
                .expect("the model request should be valid"),
        ),
    );
    let request_id = request_event.id();
    let tool_request_event = ConversationEvent::new(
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
    let tool_request_id = tool_request_event.id();
    let events = vec![
        user_event,
        turn_start_event,
        request_event,
        tool_request_event,
        ConversationEvent::new(
            conversation_id,
            ConversationEventPayload::ToolResponse(ToolResponse::new(
                tool_request_id,
                ToolOutcome::succeeded(json!({ "stdout": "/tmp" })),
            )),
        ),
        ConversationEvent::new(
            conversation_id,
            ConversationEventPayload::ModelResponse(
                ModelResponse::new(
                    request_id,
                    vec![tool_request_id],
                    ModelOutcome::Succeeded,
                    ModelContinuation::Complete,
                    None,
                )
                .expect("the model response should be valid"),
            ),
        ),
        ConversationEvent::new(
            conversation_id,
            ConversationEventPayload::TurnEnd(
                TurnEnd::new(turn_id, TurnOutcome::Succeeded)
                    .expect("the turn end should be valid"),
            ),
        ),
    ];

    let conversation = ConversationHistory::from_events(events)
        .expect("a complete turn reference chain should be valid");
    assert_eq!(conversation.events().len(), 7);
    assert_eq!(conversation.events()[0].id(), user_id);
}

#[test]
fn conversation_rejects_a_missing_turn_start() {
    let conversation_id = ConversationId::new();
    let user = user_event(conversation_id, "prompt");
    let user_id = user.id();
    let events = vec![
        user,
        record(
            conversation_id,
            ConversationEventPayload::ModelRequest(
                ModelRequest::new(
                    ConversationEventId::new(),
                    source(),
                    user_id,
                    Vec::new(),
                    None,
                    None,
                )
                .expect("the model request should be valid"),
            ),
        ),
    ];

    let error = ConversationHistory::from_events(events)
        .expect_err("a model request without its turn should be rejected");
    assert!(matches!(
        error,
        InvalidConversation::InvalidReference { .. }
    ));
}

#[test]
fn conversation_rejects_a_wrong_tool_response_target() {
    let conversation_id = ConversationId::new();
    let (turn_start, request) = turn_then_request(conversation_id);
    let events = vec![
        turn_start,
        request,
        complete(
            conversation_id,
            ConversationEventPayload::ToolResponse(ToolResponse::new(
                ConversationEventId::new(),
                ToolOutcome::succeeded(json!({ "ok": true })),
            )),
        ),
    ];

    let error = ConversationHistory::from_events(events)
        .expect_err("a tool response must reference a tool request");
    assert!(matches!(
        error,
        InvalidConversation::InvalidReference { .. }
    ));
}

#[test]
fn conversation_rejects_two_terminal_model_responses() {
    let conversation_id = ConversationId::new();
    let (turn_start, request) = turn_then_request(conversation_id);
    let request_id = request.id();
    let events = vec![
        turn_start,
        request,
        complete(
            conversation_id,
            ConversationEventPayload::ModelResponse(
                ModelResponse::new(
                    request_id,
                    Vec::new(),
                    ModelOutcome::Succeeded,
                    ModelContinuation::Complete,
                    None,
                )
                .expect("the model response should be valid"),
            ),
        ),
        complete(
            conversation_id,
            ConversationEventPayload::ModelResponse(
                ModelResponse::new(
                    request_id,
                    Vec::new(),
                    ModelOutcome::Succeeded,
                    ModelContinuation::Complete,
                    None,
                )
                .expect("the second model response should be valid"),
            ),
        ),
    ];

    let error = ConversationHistory::from_events(events)
        .expect_err("a model request must have one terminal response");
    assert!(matches!(
        error,
        InvalidConversation::InvalidReference { .. }
    ));
}

#[test]
fn conversation_rejects_overlapping_model_response_outputs() {
    let conversation_id = ConversationId::new();
    let (turn_start, first_request) = turn_then_request(conversation_id);
    let first_request_id = first_request.id();
    let assistant = complete(
        conversation_id,
        ConversationEventPayload::AssistantResponse(
            AssistantResponse::new(first_request_id, "First.".to_owned())
                .expect("the assistant response should be valid"),
        ),
    );
    let assistant_id = assistant.id();
    let second_request = complete(
        conversation_id,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(
                turn_start.id(),
                source(),
                assistant_id,
                Vec::new(),
                None,
                None,
            )
            .expect("the second model request should be valid"),
        ),
    );
    let second_request_id = second_request.id();
    let events = vec![
        turn_start,
        first_request,
        assistant,
        second_request,
        complete(
            conversation_id,
            ConversationEventPayload::ModelResponse(
                ModelResponse::new(
                    second_request_id,
                    vec![assistant_id],
                    ModelOutcome::Succeeded,
                    ModelContinuation::Complete,
                    None,
                )
                .expect("the model response should be valid"),
            ),
        ),
    ];

    let error = ConversationHistory::from_events(events)
        .expect_err("a model response output must belong to the same request");
    assert!(matches!(
        error,
        InvalidConversation::InvalidReference { .. }
    ));
}

#[test]
fn conversation_rejects_a_model_specific_event_without_a_request() {
    let conversation_id = ConversationId::new();
    let event = record(
        conversation_id,
        ConversationEventPayload::ModelSpecificEvent(
            ModelSpecificEvent::new(
                ConversationEventId::new(),
                "reasoning".to_owned(),
                1,
                json!({}),
                Some("Thinking.".to_owned()),
            )
            .expect("the model specific event should be valid"),
        ),
    );

    let error = ConversationHistory::from_events(vec![event])
        .expect_err("a model specific event without its request should be rejected");
    assert!(matches!(
        error,
        InvalidConversation::InvalidReference { .. }
    ));
}

#[test]
fn a_model_specific_event_round_trips_its_provider_payload() {
    let provider_event_type = "reasoning".to_owned();
    let message = "Thinking.".to_owned();
    let event = ModelSpecificEvent::new(
        ConversationEventId::new(),
        provider_event_type,
        2,
        json!({ "native": "kept" }),
        Some(message),
    )
    .expect("the model specific event should be valid");

    let restored: ModelSpecificEvent =
        serde_json::from_value(serde_json::to_value(&event).expect("the event should serialize"))
            .expect("the event should deserialize");
    assert_eq!(restored, event);
}

#[test]
fn an_operation_failure_round_trips_category_message_and_details() {
    let failure = OperationFailure::try_new(
        FailureCategory::TimedOut,
        "the shell command timed out after 1 seconds".to_owned(),
        Some(json!({ "timeout_seconds": 1 })),
    )
    .expect("the failure should be valid");

    let restored: OperationFailure = serde_json::from_value(
        serde_json::to_value(&failure).expect("the failure should serialize"),
    )
    .expect("the failure should deserialize");
    assert_eq!(restored, failure);
    assert_eq!(restored.category(), FailureCategory::TimedOut);
    assert_eq!(
        restored.message(),
        "the shell command timed out after 1 seconds"
    );
    assert_eq!(restored.details(), Some(&json!({ "timeout_seconds": 1 })));
    assert!(restored.retryable());
}
