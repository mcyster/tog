use super::{EmptyModelDriverOutputBatch, ModelDriverOutputBatch, TurnInput};
use tog_conversation::{
    ConversationEvent, ConversationEventId, ConversationEventPayload, ConversationHistory,
    ConversationId, Instruction, InstructionId, InstructionUnset,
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
        ConversationEventPayload::InstructionSet(
            Instruction::try_new(
                InstructionId::try_new("alpha".to_owned()).expect("the id should be valid"),
                "cli".to_owned(),
                "First.".to_owned(),
            )
            .expect("the instruction should be valid"),
        ),
    );
    let boundary = first.id();
    let second = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::InstructionSet(
            Instruction::try_new(
                InstructionId::try_new("beta".to_owned()).expect("the id should be valid"),
                "cli".to_owned(),
                "Second.".to_owned(),
            )
            .expect("the instruction should be valid"),
        ),
    );
    let unset = ConversationEvent::new(
        conversation_id,
        ConversationEventPayload::InstructionUnset(InstructionUnset::new(
            InstructionId::try_new("alpha".to_owned()).expect("the id should be valid"),
        )),
    );
    let conversation = ConversationHistory::from_events(vec![first, second, unset])
        .expect("the conversation should be valid");
    let turn_input = TurnInput::new(&conversation, ConversationEventId::new(), boundary);

    let instructions = turn_input
        .instructions()
        .expect("the boundary should resolve");
    let identities = instructions
        .iter()
        .map(|instruction| instruction.id().as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        identities,
        vec!["alpha"],
        "instructions must not include events beyond the input boundary"
    );
}
