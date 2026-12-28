use super::{EmptyModelDriverOutputBatch, ModelDriverOutputBatch, TurnInput};
use tog_conversation::{
    ConversationEvent, ConversationEventId, ConversationEventPayload, ConversationHistory,
    ConversationId, ConversationViewError, Instruction, InstructionSet, User, UserContent,
};

#[test]
fn an_empty_output_batch_is_rejected() {
    let error = ModelDriverOutputBatch::try_new(Vec::new())
        .err()
        .expect("an empty output batch should be rejected");

    assert_eq!(error, EmptyModelDriverOutputBatch);
}

#[test]
fn turn_input_instructions_respect_the_input_boundary() {
    let conversation_id = ConversationId::new();
    let first = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::Instructions(
            InstructionSet::try_new(vec![
                Instruction::try_new("cli".to_owned(), "First.".to_owned())
                    .expect("the instruction should be valid"),
            ])
            .expect("the instruction set should be valid"),
        ),
    );
    let boundary = first.id();
    let second = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::Instructions(
            InstructionSet::try_new(vec![
                Instruction::try_new("file:AGENTS.md".to_owned(), "Second.".to_owned())
                    .expect("the instruction should be valid"),
            ])
            .expect("the instruction set should be valid"),
        ),
    );
    let conversation = ConversationHistory::from_events(vec![first, second])
        .expect("the conversation should be valid");

    let bounded = TurnInput::new(&conversation, ConversationEventId::new(), boundary)
        .expect("the view should resolve");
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
        "instructions must not include events beyond the input boundary"
    );

    let latest_boundary = conversation
        .events()
        .last()
        .expect("the conversation has events")
        .id();
    let latest = TurnInput::new(&conversation, ConversationEventId::new(), latest_boundary)
        .expect("the latest view should resolve");
    let latest_sources = latest
        .instructions()
        .expect("an instruction set should be present")
        .instructions()
        .iter()
        .map(|instruction| instruction.source())
        .collect::<Vec<_>>();
    assert_eq!(
        latest_sources,
        vec!["file:AGENTS.md"],
        "the latest instruction set must replace the earlier one"
    );
}

#[test]
fn turn_input_rejects_an_unknown_input_boundary() {
    let conversation_id = ConversationId::new();
    let conversation = ConversationHistory::from_events(vec![ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::User(
            User::new(vec![UserContent::Text("Hello".to_owned())])
                .expect("the user event should be valid"),
        ),
    )])
    .expect("the conversation should be valid");
    let unknown_boundary = ConversationEventId::new();

    assert!(matches!(
        TurnInput::new(&conversation, ConversationEventId::new(), unknown_boundary),
        Err(ConversationViewError(found)) if found == unknown_boundary
    ));
}
