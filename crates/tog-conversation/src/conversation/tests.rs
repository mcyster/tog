use std::str::FromStr;

use schemars::json_schema;
use serde_json::json;

use super::history::InvalidConversation;
use super::{
    Conversation, ConversationHistory, ConversationId, ConversationView, ConversationViewError,
};
use crate::conversation::{
    AssistantResponse, Context, ConversationEvent, ConversationEventId, ConversationEventPayload,
    Instruction, InstructionSet, InterpretedEvent, ModelContinuation, ModelId, ModelOutcome,
    ModelRequest, ModelResponse, ModelSource, ModelSpecificEvent, Observation, ObservationRemoval,
    ObservationSource, ProviderId, ToolOutcome, ToolRequest, ToolResponse, TurnEnd, TurnOutcome,
    TurnStart, User, UserContent,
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

fn instruction(source: &str, content: &str) -> Instruction {
    Instruction::try_new(source.to_owned(), content.to_owned())
        .expect("the instruction should be valid")
}

fn instructions_event(
    conversation_id: ConversationId,
    instructions: Vec<Instruction>,
) -> ConversationEvent {
    let instruction_set =
        InstructionSet::try_new(instructions).expect("the instruction set should be valid");
    record(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set),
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
fn instructions_return_the_latest_set_preserving_load_order() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![
        instructions_event(
            conversation_id,
            vec![
                instruction("cli", "First."),
                instruction("file:AGENTS.md", "Second."),
            ],
        ),
        instructions_event(
            conversation_id,
            vec![
                instruction("cli", "Third."),
                instruction("cli-cfg", "Fourth."),
            ],
        ),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let instruction_set = view
        .instructions()
        .expect("an instruction set should be present");
    let effective = instruction_set
        .instructions()
        .iter()
        .map(|instruction| (instruction.source(), instruction.content()))
        .collect::<Vec<_>>();
    assert_eq!(
        effective,
        vec![("cli", "Third."), ("cli-cfg", "Fourth.")],
        "the most recent set must be returned in its load order"
    );
}

#[test]
fn a_later_instruction_set_replaces_the_previous_entire_set() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![
        instructions_event(
            conversation_id,
            vec![
                instruction("cli", "Be concise."),
                instruction("file:AGENTS.md", "Follow."),
            ],
        ),
        instructions_event(conversation_id, vec![instruction("cli", "Revised.")]),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let instruction_set = view
        .instructions()
        .expect("an instruction set should be present");
    let effective = instruction_set
        .instructions()
        .iter()
        .map(|instruction| (instruction.source(), instruction.content()))
        .collect::<Vec<_>>();
    assert_eq!(
        effective,
        vec![("cli", "Revised.")],
        "a later event must replace the entire previous set, not merge with it"
    );
}

#[test]
fn an_empty_instruction_set_clears_previous_instructions() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![
        instructions_event(conversation_id, vec![instruction("cli", "Be concise.")]),
        instructions_event(conversation_id, Vec::new()),
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let instruction_set = view
        .instructions()
        .expect("the cleared set should still be present");
    assert!(
        instruction_set.instructions().is_empty(),
        "an empty set must explicitly clear previous instructions"
    );
}

#[test]
fn instructions_return_none_before_any_instruction_set() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![user_event(conversation_id, "Hello")])
        .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    assert_eq!(
        view.instructions()
            .map(|instruction_set| instruction_set.instructions().len()),
        None,
        "no instruction set should be reported before one is supplied"
    );
}

#[test]
fn instructions_respect_the_view_boundary() {
    let conversation_id = ConversationId::new();
    let first_set = instructions_event(conversation_id, vec![instruction("cli", "First.")]);
    let boundary = first_set.id();
    let conversation = ConversationHistory::from_events(vec![
        first_set,
        instructions_event(
            conversation_id,
            vec![instruction("file:AGENTS.md", "Second.")],
        ),
    ])
    .expect("the conversation should be valid");

    let bounded = ConversationView::through(&conversation, boundary)
        .expect("the boundary event should exist");
    let bounded_sources = bounded
        .instructions()
        .expect("an instruction set should be present within the boundary")
        .instructions()
        .iter()
        .map(|instruction| instruction.source())
        .collect::<Vec<_>>();
    assert_eq!(
        bounded_sources,
        vec!["cli"],
        "instructions must respect the view's event boundary"
    );
    let latest_view = ConversationView::latest(&conversation);
    let latest_sources = latest_view
        .instructions()
        .expect("the latest set should be present")
        .instructions()
        .iter()
        .map(|instruction| instruction.source())
        .collect::<Vec<_>>();
    assert_eq!(latest_sources, vec!["file:AGENTS.md"]);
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
    let error = serde_json::from_value::<ConversationEvent>(json!({
        "conversation_id": conversation_id,
        "id": ConversationEventId::new(),
        "timestamp": "2026-08-22T18:42:31.482Z",
        "type": "instructions",
        "instructions": [{
            "source": "   ",
            "content": "Be concise."
        }]
    }))
    .expect_err("an empty instruction source must be rejected on deserialization");

    assert!(
        error
            .to_string()
            .contains("instruction source must not be empty"),
        "the rejection must identify the source, was: {error}"
    );
}

#[test]
fn conversation_rejects_a_deserialized_instruction_set_with_duplicate_sources() {
    let conversation_id = ConversationId::new();
    let error = serde_json::from_value::<ConversationEvent>(json!({
        "conversation_id": conversation_id,
        "id": ConversationEventId::new(),
        "timestamp": "2026-08-22T18:42:31.482Z",
        "type": "instructions",
        "instructions": [
            { "source": "cli", "content": "Be concise." },
            { "source": "cli", "content": "Revised." }
        ]
    }))
    .expect_err("duplicate instruction sources must be rejected on deserialization");

    assert!(
        error
            .to_string()
            .contains("instruction set repeats the source cli"),
        "the rejection must identify the duplicate source, was: {error}"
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

fn observation(source: &str, content: &str) -> Observation {
    Observation::try_new(
        ObservationSource::try_new(source.to_owned())
            .expect("the observation source should be valid"),
        content.to_owned(),
    )
    .expect("the observation should be valid")
}

fn observation_set_event(
    conversation_id: ConversationId,
    source: &str,
    content: &str,
) -> ConversationEvent {
    record(
        conversation_id,
        ConversationEventPayload::Observation(observation(source, content)),
    )
}

fn observation_removal_event(conversation_id: ConversationId, source: &str) -> ConversationEvent {
    record(
        conversation_id,
        ConversationEventPayload::ObservationRemoved(ObservationRemoval::new(
            ObservationSource::try_new(source.to_owned())
                .expect("the observation source should be valid"),
        )),
    )
}

fn model_request(
    conversation_id: ConversationId,
    turn_id: ConversationEventId,
    input_through: ConversationEventId,
) -> ConversationEvent {
    complete(
        conversation_id,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(turn_id, source(), input_through, Vec::new(), None, None)
                .expect("the model request should be valid"),
        ),
    )
}

fn turn_end_event(
    conversation_id: ConversationId,
    turn_id: ConversationEventId,
) -> ConversationEvent {
    complete(
        conversation_id,
        ConversationEventPayload::TurnEnd(
            TurnEnd::new(turn_id, TurnOutcome::Succeeded).expect("the turn end should be valid"),
        ),
    )
}

fn turn_and_request(
    conversation_id: ConversationId,
    text: &str,
) -> (ConversationEvent, ConversationEvent, ConversationEvent) {
    let user = user_event(conversation_id, text);
    let turn_start = complete(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(Some(user.id()), user.id())),
    );
    let request = model_request(conversation_id, turn_start.id(), user.id());
    (user, turn_start, request)
}

fn describe_history(history: &[InterpretedEvent]) -> Vec<String> {
    history
        .iter()
        .map(|item| match item {
            InterpretedEvent::User { .. } => "user".to_owned(),
            InterpretedEvent::Assistant { .. } => "assistant".to_owned(),
            InterpretedEvent::ToolRequest { .. } => "tool_request".to_owned(),
            InterpretedEvent::ToolResponse { .. } => "tool_response".to_owned(),
            InterpretedEvent::ModelSpecific { .. } => "model_specific".to_owned(),
            InterpretedEvent::Observation(observation_content) => format!(
                "observation {} = {}",
                observation_content.source(),
                observation_content.content()
            ),
            InterpretedEvent::ObservationRemoved(source) => format!("removed {source}"),
        })
        .collect()
}

#[test]
fn history_preserves_the_received_order_of_observation_events() {
    let conversation_id = ConversationId::new();
    let (user, turn_start, model_request) = turn_and_request(conversation_id, "Test prompt");
    let conversation = ConversationHistory::from_events(vec![
        observation_set_event(conversation_id, "cli.working_directory", "/projects"),
        user,
        turn_start,
        model_request,
    ])
    .expect("the conversation should be valid");

    let history = ConversationView::latest(&conversation).history();

    assert_eq!(
        describe_history(&history),
        vec!["observation cli.working_directory = /projects", "user"],
        "an observation recorded before the user must appear before it"
    );
}

#[test]
fn history_presents_observation_events_in_received_order() {
    let conversation_id = ConversationId::new();
    let user = user_event(conversation_id, "one");
    let turn_start = complete(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(Some(user.id()), user.id())),
    );
    let first_request = model_request(conversation_id, turn_start.id(), user.id());
    let mid_turn_observation =
        observation_set_event(conversation_id, "cli.working_directory", "/b");
    let second_request = model_request(conversation_id, turn_start.id(), mid_turn_observation.id());
    let turn_end = turn_end_event(conversation_id, turn_start.id());
    let second_user = user_event(conversation_id, "two");
    let third_turn = complete(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(
            Some(second_user.id()),
            second_user.id(),
        )),
    );
    let third_request = model_request(conversation_id, third_turn.id(), second_user.id());
    let conversation = ConversationHistory::from_events(vec![
        observation_set_event(conversation_id, "cli.working_directory", "/a"),
        user,
        turn_start,
        first_request,
        mid_turn_observation,
        second_request,
        turn_end,
        second_user,
        third_turn,
        third_request,
    ])
    .expect("the conversation should be valid");

    let history = ConversationView::latest(&conversation).history();

    assert_eq!(
        describe_history(&history),
        vec![
            "observation cli.working_directory = /a",
            "user",
            "observation cli.working_directory = /b",
            "user",
        ],
        "observation events must appear where they were recorded"
    );
}

#[test]
fn history_passes_each_observation_event_through() {
    let conversation_id = ConversationId::new();
    let (first_user, first_turn, first_request) = turn_and_request(conversation_id, "first");
    let second_user = user_event(conversation_id, "two");
    let second_turn = complete(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(
            Some(second_user.id()),
            second_user.id(),
        )),
    );
    let second_request = model_request(conversation_id, second_turn.id(), second_user.id());
    let first_turn_id = first_turn.id();
    let conversation = ConversationHistory::from_events(vec![
        observation_set_event(conversation_id, "cli.working_directory", "/a"),
        first_user,
        first_turn,
        first_request,
        turn_end_event(conversation_id, first_turn_id),
        observation_set_event(conversation_id, "cli.working_directory", "/b"),
        observation_set_event(conversation_id, "cli.working_directory", "/a"),
        second_user,
        second_turn,
        second_request,
    ])
    .expect("the conversation should be valid");

    let history = ConversationView::latest(&conversation).history();

    assert_eq!(
        describe_history(&history),
        vec![
            "observation cli.working_directory = /a",
            "user",
            "observation cli.working_directory = /b",
            "observation cli.working_directory = /a",
            "user",
        ],
        "each observation event must be passed through as recorded"
    );
}

#[test]
fn history_passes_an_observation_removal_through() {
    let conversation_id = ConversationId::new();
    let (first_user, first_turn, first_request) = turn_and_request(conversation_id, "first");
    let second_user = user_event(conversation_id, "two");
    let second_turn = complete(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(
            Some(second_user.id()),
            second_user.id(),
        )),
    );
    let second_request = model_request(conversation_id, second_turn.id(), second_user.id());
    let first_turn_id = first_turn.id();
    let conversation = ConversationHistory::from_events(vec![
        observation_set_event(conversation_id, "cli.working_directory", "/a"),
        first_user,
        first_turn,
        first_request,
        turn_end_event(conversation_id, first_turn_id),
        observation_removal_event(conversation_id, "cli.working_directory"),
        second_user,
        second_turn,
        second_request,
    ])
    .expect("the conversation should be valid");

    let history = ConversationView::latest(&conversation).history();

    assert_eq!(
        describe_history(&history),
        vec![
            "observation cli.working_directory = /a",
            "user",
            "removed cli.working_directory",
            "user",
        ],
        "an observation removal event must appear where it was recorded"
    );
}

#[test]
fn history_presents_observation_events_to_later_in_turn_invocations() {
    let conversation_id = ConversationId::new();
    let user = user_event(conversation_id, "one");
    let turn_start = complete(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(Some(user.id()), user.id())),
    );
    let first_request = model_request(conversation_id, turn_start.id(), user.id());
    let mid_turn_observation =
        observation_set_event(conversation_id, "cli.working_directory", "/b");
    let second_request = model_request(conversation_id, turn_start.id(), mid_turn_observation.id());
    let first_request_id = first_request.id();
    let second_request_id = second_request.id();
    let conversation = ConversationHistory::from_events(vec![
        observation_set_event(conversation_id, "cli.working_directory", "/a"),
        user,
        turn_start,
        first_request,
        mid_turn_observation,
        second_request,
    ])
    .expect("the conversation should be valid");

    let first_view = ConversationView::through(&conversation, first_request_id)
        .expect("the boundary event should exist")
        .history();
    let second_view = ConversationView::through(&conversation, second_request_id)
        .expect("the boundary event should exist")
        .history();

    assert_eq!(
        describe_history(&first_view),
        vec!["observation cli.working_directory = /a", "user"],
        "the first invocation sees the events recorded before it"
    );
    assert_eq!(
        describe_history(&second_view),
        vec![
            "observation cli.working_directory = /a",
            "user",
            "observation cli.working_directory = /b",
        ],
        "a later invocation in the same turn sees the observation event recorded before it"
    );
}

#[test]
fn observations_reflect_the_effective_state() {
    let conversation_id = ConversationId::new();
    let (first_user, first_turn, first_request) = turn_and_request(conversation_id, "first");
    let second_user = user_event(conversation_id, "two");
    let second_turn = complete(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(
            Some(second_user.id()),
            second_user.id(),
        )),
    );
    let second_request = model_request(conversation_id, second_turn.id(), second_user.id());
    let first_turn_id = first_turn.id();
    let first_request_id = first_request.id();
    let conversation = ConversationHistory::from_events(vec![
        observation_set_event(conversation_id, "cli.working_directory", "/a"),
        first_user,
        first_turn,
        first_request,
        turn_end_event(conversation_id, first_turn_id),
        observation_set_event(conversation_id, "cli.working_directory", "/b"),
        second_user,
        second_turn,
        second_request,
    ])
    .expect("the conversation should be valid");

    let first_view = ConversationView::through(&conversation, first_request_id)
        .expect("the view should resolve");
    let observations = first_view.observations();
    assert_eq!(
        observations
            .iter()
            .map(|value| (value.source().as_str(), value.content()))
            .collect::<Vec<_>>(),
        vec![("cli.working_directory", "/a")],
        "observations reflect the effective state at the view"
    );
}

#[test]
fn observation_returns_the_effective_value_for_a_source() {
    let conversation_id = ConversationId::new();
    let (first_user, first_turn, first_request) = turn_and_request(conversation_id, "first");
    let second_user = user_event(conversation_id, "two");
    let second_turn = complete(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(
            Some(second_user.id()),
            second_user.id(),
        )),
    );
    let second_request = model_request(conversation_id, second_turn.id(), second_user.id());
    let first_turn_id = first_turn.id();
    let source = ObservationSource::try_new("cli.working_directory".to_owned())
        .expect("the observation source should be valid");
    let conversation = ConversationHistory::from_events(vec![
        observation_set_event(conversation_id, "cli.working_directory", "/a"),
        first_user,
        first_turn,
        first_request,
        turn_end_event(conversation_id, first_turn_id),
        observation_set_event(conversation_id, "cli.working_directory", "/b"),
        second_user,
        second_turn,
        second_request,
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    let effective = view
        .observation(&source)
        .expect("the observation should be present");
    assert_eq!(
        (effective.source().as_str(), effective.content()),
        ("cli.working_directory", "/b")
    );
}

#[test]
fn observation_returns_none_after_a_removal_or_before_any_set() {
    let conversation_id = ConversationId::new();
    let (first_user, first_turn, first_request) = turn_and_request(conversation_id, "first");
    let second_user = user_event(conversation_id, "two");
    let second_turn = complete(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(
            Some(second_user.id()),
            second_user.id(),
        )),
    );
    let second_request = model_request(conversation_id, second_turn.id(), second_user.id());
    let first_turn_id = first_turn.id();
    let source = ObservationSource::try_new("cli.working_directory".to_owned())
        .expect("the observation source should be valid");
    let absent = ObservationSource::try_new("time.current".to_owned())
        .expect("the observation source should be valid");
    let conversation = ConversationHistory::from_events(vec![
        observation_set_event(conversation_id, "cli.working_directory", "/a"),
        first_user,
        first_turn,
        first_request,
        turn_end_event(conversation_id, first_turn_id),
        observation_removal_event(conversation_id, "cli.working_directory"),
        second_user,
        second_turn,
        second_request,
    ])
    .expect("the conversation should be valid");

    let view = ConversationView::latest(&conversation);
    assert!(
        view.observation(&source).is_none(),
        "a removed observation must not be effective"
    );
    assert!(
        view.observation(&absent).is_none(),
        "a never-set observation must not be effective"
    );
}
