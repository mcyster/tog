use std::error::Error;
use std::fmt::{Display, Formatter};

use serde::{Deserialize, Serialize};

use super::ConversationEventId;
use crate::tool::{InvalidOperationFailure, OperationFailure};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct TurnEnd {
    turn_id: ConversationEventId,
    outcome: TurnOutcome,
}

impl TurnEnd {
    pub fn new(
        turn_id: ConversationEventId,
        outcome: TurnOutcome,
    ) -> Result<Self, InvalidTurnOutcome> {
        let turn_end = Self { turn_id, outcome };
        turn_end.ensure_valid()?;
        Ok(turn_end)
    }

    pub fn turn_id(&self) -> ConversationEventId {
        self.turn_id
    }

    pub fn outcome(&self) -> &TurnOutcome {
        &self.outcome
    }

    pub fn describe(&self) -> String {
        match &self.outcome {
            TurnOutcome::Succeeded => "succeeded".to_owned(),
            TurnOutcome::Failed { failure } => format!("failed: {}", failure.message()),
        }
    }

    pub(crate) fn ensure_valid(&self) -> Result<(), InvalidTurnOutcome> {
        if let TurnOutcome::Failed { failure } = &self.outcome {
            failure
                .ensure_valid()
                .map_err(InvalidTurnOutcome::Failure)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnOutcome {
    Succeeded,
    Failed { failure: OperationFailure },
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidTurnOutcome {
    Failure(InvalidOperationFailure),
}

impl Display for InvalidTurnOutcome {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failure(error) => Display::fmt(error, formatter),
        }
    }
}

impl Error for InvalidTurnOutcome {}
