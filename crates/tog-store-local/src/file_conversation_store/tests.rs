use std::io::Write;
use std::path::PathBuf;
use std::str::FromStr;

use schemars::json_schema;
use serde_json::json;

use super::{ConversationEventRecord, FileConversationStore, log};
use tog_conversation::{
    Conversation, ConversationEvent, ConversationEventId, ConversationEventPayload, ConversationId,
    ConversationStore, ConversationStoreError, Instruction, InstructionSet, InvalidAppend,
    ModelContinuation, ModelData, ModelId, ModelOutcome, ModelRequest, ModelResponse, ModelSource,
    Observation, ObservationRemoval, ObservationSource, ProviderId, ToolOutcome, ToolRequest,
    ToolResponse, TurnEnd, TurnOutcome, TurnStart, User, UserContent,
};
use tog_tool::{ToolDefinition, ToolName, ToolsetDefinition};

fn temporary_store() -> FileConversationStore {
    let directory = std::env::temp_dir().join(format!("tog-test-{}", uuid::Uuid::now_v7()));
    FileConversationStore::new(directory).expect("the conversation store should be created")
}

fn conversation_event_log_path(
    store: &FileConversationStore,
    conversation_id: ConversationId,
) -> PathBuf {
    log::log_path(&store.conversation_directory(conversation_id))
}

fn user_event(conversation_id: ConversationId, content: &str) -> ConversationEvent {
    ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::User(
            User::new(vec![UserContent::Text(content.to_owned())])
                .expect("the user event should be valid"),
        ),
    )
}

fn loaded(store: &FileConversationStore, conversation_id: ConversationId) -> Box<dyn Conversation> {
    store
        .get(conversation_id)
        .unwrap_or_else(|error| panic!("the conversation should load: {error}"))
}

fn load_error(
    store: &FileConversationStore,
    conversation_id: ConversationId,
) -> ConversationStoreError {
    match store.get(conversation_id) {
        Ok(_) => panic!("the conversation should fail to load"),
        Err(error) => error,
    }
}

fn user_record(
    conversation_id: ConversationId,
    position: u64,
    content: &str,
) -> ConversationEventRecord {
    ConversationEventRecord::new(position, user_event(conversation_id, content))
}

fn tool_definition(name: &str) -> ToolDefinition {
    ToolDefinition::try_new(
        ToolName::try_new(name.to_owned()).expect("the tool name should be valid"),
        Some("Run a command.".to_owned()),
        json_schema!({ "type": "object" }),
        Some(json_schema!({ "type": "object" })),
    )
    .expect("the tool definition should be valid")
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
    ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set),
    )
}

fn tool_request_event(
    model_request_id: ConversationEventId,
    arguments: &str,
) -> ConversationEventPayload {
    ConversationEventPayload::ToolRequest(
        ToolRequest::try_new(
            model_request_id,
            ToolName::try_new("shell".to_owned()).expect("the tool name should be valid"),
            serde_json::from_str(arguments).expect("the arguments should be JSON"),
            None,
        )
        .expect("the tool request should be valid"),
    )
}

#[test]
fn crc32_matches_the_standard_check_value() {
    assert_eq!(log::crc32(b"123456789"), 0xcbf4_3926);
}

#[test]
fn event_store_assigns_canonical_envelope_metadata() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();

    store
        .append(
            conversation_id,
            None,
            vec![user_event(conversation_id, "first")],
        )
        .expect("the first event should be persisted");
    let first_head = loaded(&store, conversation_id)
        .events()
        .last()
        .map(|event| event.id());
    store
        .append(
            conversation_id,
            first_head,
            vec![user_event(conversation_id, "second")],
        )
        .expect("the second event should be persisted");

    let conversation = loaded(&store, conversation_id);
    let first_event = &conversation.events()[0];
    let second_event = &conversation.events()[1];

    assert_eq!(first_event.conversation_id(), conversation_id);
    assert_ne!(first_event.timestamp(), time::OffsetDateTime::UNIX_EPOCH);
    assert_eq!(second_event.conversation_id(), conversation_id);
    assert_ne!(second_event.timestamp(), time::OffsetDateTime::UNIX_EPOCH);
    assert_ne!(second_event.id(), first_event.id());
}

#[test]
fn event_identity_and_timestamp_survive_append_and_load() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();

    let event = user_event(conversation_id, "plain");
    let event_id = event.id();
    let event_timestamp = event.timestamp();
    store
        .append(conversation_id, None, vec![event])
        .expect("the event should be persisted");
    let conversation = loaded(&store, conversation_id);

    assert_eq!(conversation.events()[0].id(), event_id);
    assert_eq!(conversation.events()[0].timestamp(), event_timestamp);
    assert_eq!(conversation.events()[0].conversation_id(), conversation_id);
}

#[test]
fn appending_an_event_batch_commits_its_events_in_order() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();

    let first = user_event(conversation_id, "first");
    let second = user_event(conversation_id, "second");
    let third = user_event(conversation_id, "third");
    let first_id = first.id();
    let second_id = second.id();
    let third_id = third.id();
    store
        .append(conversation_id, None, vec![first, second, third])
        .expect("the batch should be persisted");

    let conversation = loaded(&store, conversation_id);
    assert_eq!(
        conversation
            .events()
            .iter()
            .map(|event| event.id())
            .collect::<Vec<_>>(),
        vec![first_id, second_id, third_id]
    );
}

#[test]
fn appending_after_a_stale_head_is_rejected() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();

    store
        .append(
            conversation_id,
            None,
            vec![user_event(conversation_id, "first")],
        )
        .expect("the first event should be persisted");

    let stale_head = ConversationEventId::new();
    let error = store
        .append(
            conversation_id,
            Some(stale_head),
            vec![user_event(conversation_id, "second")],
        )
        .expect_err("appending after a stale head should conflict");
    assert!(matches!(
        error,
        ConversationStoreError::Conflict {
            expected: Some(expected),
            current: Some(_),
        } if expected == stale_head
    ));
}

#[test]
fn appending_without_an_expectation_requires_an_empty_history() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();

    store
        .append(
            conversation_id,
            None,
            vec![user_event(conversation_id, "first")],
        )
        .expect("the first event should be persisted");

    let error = store
        .append(
            conversation_id,
            None,
            vec![user_event(conversation_id, "second")],
        )
        .expect_err("appending without an expectation should conflict on a non-empty history");
    assert!(matches!(
        error,
        ConversationStoreError::Conflict {
            expected: None,
            current: Some(_),
        }
    ));
}

#[test]
fn a_stale_write_does_not_commit() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();

    store
        .append(
            conversation_id,
            None,
            vec![user_event(conversation_id, "first")],
        )
        .expect("the first event should be persisted");

    let stale_head = ConversationEventId::new();
    assert!(
        store
            .append(
                conversation_id,
                Some(stale_head),
                vec![user_event(conversation_id, "stale")],
            )
            .is_err()
    );

    let conversation = loaded(&store, conversation_id);
    assert_eq!(conversation.events().len(), 1);
    assert_eq!(conversation.events()[0].payload().describe(), "user first");
}

#[test]
fn appending_an_event_from_another_conversation_is_rejected() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();
    let other_conversation_id = ConversationId::new();

    let error = store
        .append(
            conversation_id,
            None,
            vec![user_event(other_conversation_id, "stray")],
        )
        .expect_err("appending an event from another conversation should be rejected");

    assert!(matches!(
        error,
        ConversationStoreError::InvalidAppend(InvalidAppend::WrongConversation {
            expected,
            found,
        }) if expected == conversation_id && found == other_conversation_id
    ));
    assert!(
        store.get(conversation_id).is_err(),
        "the rejected append must not leave a partially written conversation"
    );
}

#[test]
fn appending_duplicate_event_ids_is_rejected() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();

    let first = user_event(conversation_id, "first");
    let first_id = first.id();
    store
        .append(conversation_id, None, vec![first.clone()])
        .expect("the first event should be persisted");

    let error = store
        .append(conversation_id, Some(first_id), vec![first.clone()])
        .expect_err("appending a duplicate event id should be rejected");
    assert!(matches!(
        error,
        ConversationStoreError::InvalidAppend(InvalidAppend::DuplicateEventId { event_id })
            if event_id == first_id
    ));
}

#[test]
fn a_batch_with_duplicate_event_ids_is_rejected_without_committing() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();

    let first = user_event(conversation_id, "first");
    let error = store
        .append(conversation_id, None, vec![first.clone(), first.clone()])
        .expect_err("a batch that repeats an event id should be rejected");
    assert!(matches!(
        error,
        ConversationStoreError::InvalidAppend(InvalidAppend::DuplicateEventId { event_id })
            if event_id == first.id()
    ));
    assert!(
        store.get(conversation_id).is_err(),
        "the rejected batch must not leave a partially written conversation"
    );
}

#[test]
fn event_store_rejects_committed_positions_with_a_gap() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();
    let events = vec![
        user_record(conversation_id, 0, "first"),
        user_record(conversation_id, 2, "second"),
    ];
    std::fs::create_dir_all(store.conversation_directory(conversation_id))
        .expect("the conversation directory should be created");
    std::fs::write(
        conversation_event_log_path(&store, conversation_id),
        log::encode_batch(&events).expect("the batch should encode"),
    )
    .expect("the log should be written");

    let error = load_error(&store, conversation_id);
    assert!(matches!(error, ConversationStoreError::CorruptData));
    assert_eq!(error.to_string(), "corrupt conversation data");
    assert!(
        store
            .append(
                conversation_id,
                None,
                vec![user_event(conversation_id, "third")]
            )
            .is_err()
    );
}

#[test]
fn recovery_ignores_an_incomplete_trailing_batch() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();
    store
        .append(
            conversation_id,
            None,
            vec![user_event(conversation_id, "committed")],
        )
        .expect("the committed event should be persisted");
    let log_path = conversation_event_log_path(&store, conversation_id);
    let torn_batch = log::encode_batch(&[user_record(conversation_id, 1, "torn")])
        .expect("the torn batch should encode");
    let mut log_file = std::fs::OpenOptions::new()
        .append(true)
        .open(&log_path)
        .expect("the log should open");
    log_file
        .write_all(&torn_batch[..torn_batch.len() - 8])
        .expect("the torn tail should be written");

    let conversation = loaded(&store, conversation_id);
    assert_eq!(conversation.events().len(), 1);

    store
        .append(
            conversation_id,
            conversation.events().last().map(|event| event.id()),
            vec![user_event(conversation_id, "after")],
        )
        .expect("the torn tail should be discarded");
    let conversation = loaded(&store, conversation_id);
    assert_eq!(conversation.events().len(), 2);
}

#[test]
fn recovery_ignores_a_complete_transaction_without_a_commit_marker() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();
    store
        .append(
            conversation_id,
            None,
            vec![user_event(conversation_id, "committed")],
        )
        .expect("the committed event should be persisted");
    let log_path = conversation_event_log_path(&store, conversation_id);
    let mut uncommitted = Vec::new();
    uncommitted.extend_from_slice(b"{\"transaction\":\"begin\"}\n");
    let event = user_record(conversation_id, 1, "uncommitted");
    serde_json::to_writer(&mut uncommitted, &event).expect("the event should encode");
    uncommitted.push(b'\n');
    let mut log_file = std::fs::OpenOptions::new()
        .append(true)
        .open(&log_path)
        .expect("the log should open");
    log_file
        .write_all(&uncommitted)
        .expect("the uncommitted transaction should be written");

    let conversation = loaded(&store, conversation_id);
    assert_eq!(conversation.events().len(), 1);

    store
        .append(
            conversation_id,
            conversation.events().last().map(|event| event.id()),
            vec![user_event(conversation_id, "after")],
        )
        .expect("the uncommitted transaction should be discarded");
    let conversation = loaded(&store, conversation_id);
    assert_eq!(conversation.events().len(), 2);
}

#[test]
fn corruption_inside_committed_history_is_rejected() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();
    store
        .append(
            conversation_id,
            None,
            vec![user_event(conversation_id, "first")],
        )
        .expect("the event should be persisted");
    let log_path = conversation_event_log_path(&store, conversation_id);
    let mut bytes = std::fs::read(&log_path).expect("the log should be readable");
    let content_offset = bytes
        .windows(b"first".len())
        .position(|window| window == b"first")
        .expect("the event content should be present");
    bytes[content_offset] = b'F';
    std::fs::write(&log_path, &bytes).expect("the corrupted log should be written");

    let error = load_error(&store, conversation_id);
    assert!(matches!(error, ConversationStoreError::CorruptData));
}

#[test]
fn event_store_round_trips_tool_definitions_requests_and_responses() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();
    let tool_definition = tool_definition("shell");

    let user = user_event(conversation_id, "run pwd");
    let user_id = user.id();
    store
        .append(conversation_id, None, vec![user])
        .expect("the user event should persist");
    let turn_start = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(Some(user_id), user_id)),
    );
    let turn_id = turn_start.id();
    store
        .append(conversation_id, Some(user_id), vec![turn_start])
        .expect("the turn start should persist");
    let model_request = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(
                turn_id,
                ModelSource::new(
                    ProviderId::from_str("test").expect("the provider should be valid"),
                    ModelId::from_str("model").expect("the model should be valid"),
                ),
                turn_id,
                Vec::new(),
                None,
                None,
            )
            .expect("the model request should be valid"),
        ),
    );
    let model_request_id = model_request.id();
    store
        .append(conversation_id, Some(turn_id), vec![model_request])
        .expect("the model request should persist");
    let tool_request_event = tool_request_event(model_request_id, r#"{ "command": "pwd" }"#);
    let tools = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::Tools(
            ToolsetDefinition::try_new(vec![tool_definition.clone()])
                .expect("the toolset definition should be valid"),
        ),
    );
    let tool_request_event = ConversationEvent::new(conversation_id, tool_request_event);
    let tool_request_id = tool_request_event.id();
    store
        .append(
            conversation_id,
            Some(model_request_id),
            vec![tools, tool_request_event],
        )
        .expect("the tool definitions and request should persist");
    store
        .append(
            conversation_id,
            Some(tool_request_id),
            vec![
                ConversationEvent::new(
                    conversation_id,
                    ConversationEventPayload::ToolResponse(ToolResponse::new(
                        tool_request_id,
                        ToolOutcome::succeeded(json!({ "stdout": "/tmp\n" })),
                    )),
                ),
                ConversationEvent::new(
                    conversation_id,
                    ConversationEventPayload::ModelResponse(
                        ModelResponse::new(
                            model_request_id,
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
            ],
        )
        .expect("the tool response and turn end should persist");

    let conversation = loaded(&store, conversation_id);
    let view = tog_conversation::ConversationView::latest(conversation.as_ref());
    let tools = view.tools().expect("the tools should be declared");
    assert_eq!(tools.tools().len(), 1);
    assert_eq!(tools.tools()[0].clone(), tool_definition);
    let recorded_tool_request = conversation.events()[4].payload();
    assert!(matches!(
        recorded_tool_request,
        ConversationEventPayload::ToolRequest(request)
            if request.tool_name().as_str() == "shell"
    ));
    let tool_response = conversation.events()[5].payload();
    assert!(matches!(
        tool_response,
        ConversationEventPayload::ToolResponse(response)
            if response.tool_request_id() == tool_request_id
    ));
}

#[test]
fn event_store_round_trips_instruction_history_and_the_latest_set() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();
    let initial = instructions_event(
        conversation_id,
        vec![
            instruction("cli", "First."),
            instruction("file:AGENTS.md", "Second."),
        ],
    );
    let initial_id = initial.id();
    store
        .append(conversation_id, None, vec![initial])
        .expect("the initial set should persist");

    let replacement = instructions_event(conversation_id, vec![instruction("cli", "Revised.")]);
    let replacement_id = replacement.id();
    store
        .append(conversation_id, Some(initial_id), vec![replacement])
        .expect("the replacement set should persist");

    let after_replacement = loaded(&store, conversation_id);
    let replacement_view = tog_conversation::ConversationView::latest(after_replacement.as_ref());
    let reconstructed = replacement_view
        .instructions()
        .expect("the latest instruction set must be present")
        .instructions()
        .iter()
        .map(|instruction| instruction.content())
        .collect::<Vec<_>>();
    assert_eq!(
        reconstructed,
        vec!["Revised."],
        "the whole replacement set must survive persistence"
    );

    let cleared = instructions_event(conversation_id, Vec::new());
    store
        .append(conversation_id, Some(replacement_id), vec![cleared])
        .expect("the cleared set should persist");

    let conversation = loaded(&store, conversation_id);
    assert_eq!(
        conversation.events().len(),
        3,
        "the full instruction history must survive persistence"
    );
    let view = tog_conversation::ConversationView::latest(conversation.as_ref());
    let effective_sources = view
        .instructions()
        .expect("the latest instruction set must be present")
        .instructions()
        .iter()
        .map(|instruction| instruction.source())
        .collect::<Vec<_>>();
    assert_eq!(
        effective_sources,
        Vec::<&str>::new(),
        "the latest set must reflect the clearing event"
    );
}

#[test]
fn model_data_round_trips_an_opaque_payload() {
    let model_data = ModelData::new(
        [("call_id".to_owned(), json!("call_native"))]
            .into_iter()
            .collect(),
    )
    .expect("the model data should be valid");

    let restored: ModelData = serde_json::from_value(
        serde_json::to_value(&model_data).expect("the data should serialize"),
    )
    .expect("the data should deserialize");
    assert_eq!(restored, model_data);
    assert_eq!(restored.content()["call_id"], "call_native");
}

#[test]
fn competing_writers_appending_after_the_same_event_commit_exactly_once() {
    let directory = std::env::temp_dir().join(format!("tog-race-{}", uuid::Uuid::now_v7()));
    let first_store =
        FileConversationStore::new(directory.clone()).expect("the first store should be created");
    let second_store =
        FileConversationStore::new(directory.clone()).expect("the second store should be created");
    let conversation_id = ConversationId::new();
    first_store
        .append(
            conversation_id,
            None,
            vec![user_event(conversation_id, "first")],
        )
        .expect("the initial event should be persisted");
    let shared_head = first_store
        .get(conversation_id)
        .expect("the conversation should load")
        .events()
        .last()
        .map(|event| event.id());

    let first_writer = std::thread::spawn(move || {
        first_store
            .append(
                conversation_id,
                shared_head,
                vec![user_event(conversation_id, "from first writer")],
            )
            .map(|_| true)
    });
    let second_writer = std::thread::spawn(move || {
        second_store
            .append(
                conversation_id,
                shared_head,
                vec![user_event(conversation_id, "from second writer")],
            )
            .map(|_| true)
    });
    let first_result = first_writer.join().expect("the first writer should finish");
    let second_result = second_writer
        .join()
        .expect("the second writer should finish");
    assert_ne!(
        first_result.is_ok(),
        second_result.is_ok(),
        "exactly one competing writer should commit"
    );

    let conversation = FileConversationStore::new(directory)
        .expect("the observing store should be created")
        .get(conversation_id)
        .expect("the conversation should load");
    assert_eq!(conversation.events().len(), 2);
}

#[test]
fn event_store_round_trips_observation_history_and_effective_observations() {
    let store = temporary_store();
    let conversation_id = ConversationId::new();
    let first = observation_event(conversation_id, "cli.working_directory", "/home/mark");
    let first_id = first.id();
    store
        .append(conversation_id, None, vec![first])
        .expect("the first observation should persist");
    let removal = observation_removal_event(conversation_id, "cli.working_directory");
    let removal_id = removal.id();
    store
        .append(conversation_id, Some(first_id), vec![removal])
        .expect("the removal should persist");
    let replacement = observation_event(
        conversation_id,
        "cli.working_directory",
        "/home/mark/projects/health-log",
    );
    store
        .append(conversation_id, Some(removal_id), vec![replacement])
        .expect("the replacement should persist");

    let conversation = loaded(&store, conversation_id);
    assert_eq!(
        conversation.events().len(),
        3,
        "the full observation history must survive persistence"
    );
    let view = tog_conversation::ConversationView::latest(conversation.as_ref());
    let source = tog_conversation::ObservationSource::try_new("cli.working_directory".to_owned())
        .expect("the observation source should be valid");
    let effective = view
        .observation(&source)
        .map(|value| (value.source().as_str(), value.content()));
    assert_eq!(
        effective,
        Some(("cli.working_directory", "/home/mark/projects/health-log")),
        "the reconstructed effective observation must reflect the lifecycle"
    );
}

fn observation_event(
    conversation_id: ConversationId,
    source: &str,
    content: &str,
) -> ConversationEvent {
    ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::Observation(
            Observation::try_new(
                ObservationSource::try_new(source.to_owned())
                    .expect("the observation source should be valid"),
                content.to_owned(),
            )
            .expect("the observation should be valid"),
        ),
    )
}

fn observation_removal_event(conversation_id: ConversationId, source: &str) -> ConversationEvent {
    ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::ObservationRemoved(ObservationRemoval::new(
            ObservationSource::try_new(source.to_owned())
                .expect("the observation source should be valid"),
        )),
    )
}
