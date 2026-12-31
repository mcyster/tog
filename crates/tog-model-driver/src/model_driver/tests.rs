use std::str::FromStr;

use super::{
    EmptyModelDriverOutputBatch, ModelDriverOutputBatch, ModelRequestInput, ModelRequestInputError,
};
use tog_conversation::{
    Conversation, ConversationEvent, ConversationEventId, ConversationEventPayload,
    ConversationHistory, ConversationId, ConversationViewError, Instruction, InstructionSet,
    ModelId, ModelRequest, ModelSource, ProviderId, TurnStart, User, UserContent,
};

#[test]
fn an_empty_output_batch_is_rejected() {
    let error = ModelDriverOutputBatch::try_new(Vec::new())
        .err()
        .expect("an empty output batch should be rejected");

    assert_eq!(error, EmptyModelDriverOutputBatch);
}

fn instruction_set(entries: &[(&str, &str)]) -> InstructionSet {
    InstructionSet::try_new(
        entries
            .iter()
            .map(|&(source, content)| {
                Instruction::try_new(source.to_owned(), content.to_owned())
                    .expect("the instruction should be valid")
            })
            .collect(),
    )
    .expect("the instruction set should be valid")
}

fn source() -> ModelSource {
    ModelSource::new(
        ProviderId::from_str("test").expect("the provider should be valid"),
        ModelId::from_str("test-model").expect("the model should be valid"),
    )
}

fn request_input(
    conversation_id: ConversationId,
) -> (ConversationEvent, ConversationEvent, ConversationEvent) {
    let first = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set(&[("cli", "First.")])),
    );
    let boundary = first.id();
    let turn_start = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(None, boundary)),
    );
    let request = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(turn_start.id(), source(), boundary, Vec::new(), None, None)
                .expect("the model request should be valid"),
        ),
    );
    (first, turn_start, request)
}

#[test]
fn model_request_input_bounds_the_view_at_the_recorded_input_through() {
    let conversation_id = ConversationId::new();
    let (first, turn_start, request) = request_input(conversation_id);
    let request_id = request.id();
    let later = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set(&[("file:AGENTS.md", "Second.")])),
    );
    let conversation = ConversationHistory::from_events(vec![first, turn_start, request, later])
        .expect("the conversation should be valid");

    let input = ModelRequestInput::new(&conversation, request_id)
        .expect("the model request input should resolve");
    let sources = input
        .instructions()
        .expect("an instruction set should be present")
        .instructions()
        .iter()
        .map(|instruction| instruction.source())
        .collect::<Vec<_>>();
    assert_eq!(
        sources,
        vec!["cli"],
        "the recorded input boundary must exclude later events"
    );
}

#[test]
fn model_request_input_rejects_a_missing_request() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::User(
            User::new(vec![UserContent::Text("Hello".to_owned())])
                .expect("the user event should be valid"),
        ),
    )])
    .expect("the conversation should be valid");
    let unknown_request = ConversationEventId::new();

    assert!(matches!(
        ModelRequestInput::new(&conversation, unknown_request),
        Err(ModelRequestInputError::Missing { model_request_id })
            if model_request_id == unknown_request
    ));
}

#[test]
fn model_request_input_rejects_a_non_request_event() {
    let conversation_id = ConversationId::new();
    let user = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::User(
            User::new(vec![UserContent::Text("Hello".to_owned())])
                .expect("the user event should be valid"),
        ),
    );
    let user_id = user.id();
    let conversation =
        ConversationHistory::from_events(vec![user]).expect("the conversation should be valid");

    assert!(matches!(
        ModelRequestInput::new(&conversation, user_id),
        Err(ModelRequestInputError::NotAModelRequest { model_request_id })
            if model_request_id == user_id
    ));
}

struct UncommittedBoundaryConversation(ConversationId, Vec<ConversationEvent>);

impl Conversation for UncommittedBoundaryConversation {
    fn id(&self) -> ConversationId {
        self.0
    }

    fn events(&self) -> &[ConversationEvent] {
        &self.1
    }
}

#[test]
fn model_request_input_propagates_an_uncommitted_input_boundary() {
    let conversation_id = ConversationId::new();
    let first = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::Instructions(instruction_set(&[("cli", "First.")])),
    );
    let turn_start = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::TurnStart(TurnStart::new(None, first.id())),
    );
    let boundary = ConversationEventId::new();
    let request = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::ModelRequest(
            ModelRequest::new(turn_start.id(), source(), boundary, Vec::new(), None, None)
                .expect("the model request should be valid"),
        ),
    );
    let request_id = request.id();
    let conversation =
        UncommittedBoundaryConversation(conversation_id, vec![first, turn_start, request]);

    let error = ModelRequestInput::new(&conversation, request_id)
        .err()
        .expect("an uncommitted input boundary should be rejected");
    assert_eq!(
        error,
        ModelRequestInputError::UnboundedInput(ConversationViewError(boundary)),
        "the underlying conversation view error must be preserved"
    );
}
