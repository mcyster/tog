use std::error::Error;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

use serde::de::Error as DeserializeError;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct InstructionId(String);

impl InstructionId {
    pub fn try_new(unvalidated_id: String) -> Result<Self, InvalidInstructionId> {
        let normalized_id = unvalidated_id.trim();
        if normalized_id.is_empty() {
            return Err(InvalidInstructionId::Empty);
        }
        Ok(Self(normalized_id.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for InstructionId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl FromStr for InstructionId {
    type Err = InvalidInstructionId;

    fn from_str(unvalidated_id: &str) -> Result<Self, Self::Err> {
        Self::try_new(unvalidated_id.to_owned())
    }
}

impl<'de> Deserialize<'de> for InstructionId {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        let unvalidated_id = String::deserialize(deserializer)?;
        Self::try_new(unvalidated_id).map_err(DeserializerType::Error::custom)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidInstructionId {
    Empty,
}

impl Display for InvalidInstructionId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(formatter, "instruction identity must not be empty"),
        }
    }
}

impl Error for InvalidInstructionId {}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Instruction {
    #[serde(rename = "instruction_id")]
    id: InstructionId,
    source: String,
    content: String,
}

#[derive(Deserialize)]
struct InstructionSchema {
    #[serde(rename = "instruction_id")]
    id: InstructionId,
    source: String,
    content: String,
}

impl<'de> Deserialize<'de> for Instruction {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        let schema = InstructionSchema::deserialize(deserializer)?;
        Self::try_new(schema.id, schema.source, schema.content)
            .map_err(DeserializerType::Error::custom)
    }
}

impl Instruction {
    pub fn try_new(
        id: InstructionId,
        source: String,
        content: String,
    ) -> Result<Self, InvalidInstruction> {
        let instruction = Self {
            id,
            source: source.trim().to_owned(),
            content,
        };
        instruction.ensure_valid()?;
        Ok(instruction)
    }

    pub fn id(&self) -> &InstructionId {
        &self.id
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn describe(&self) -> String {
        self.id.to_string()
    }

    pub(crate) fn ensure_valid(&self) -> Result<(), InvalidInstruction> {
        if self.source.trim().is_empty() {
            return Err(InvalidInstruction::EmptySource);
        }
        if self.content.trim().is_empty() {
            return Err(InvalidInstruction::EmptyContent);
        }
        Ok(())
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidInstruction {
    EmptySource,
    EmptyContent,
}

impl Display for InvalidInstruction {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptySource => write!(formatter, "instruction source must not be empty"),
            Self::EmptyContent => write!(formatter, "instruction content must not be empty"),
        }
    }
}

impl Error for InvalidInstruction {}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct InstructionUnset {
    #[serde(rename = "instruction_id")]
    id: InstructionId,
}

impl InstructionUnset {
    pub fn new(id: InstructionId) -> Self {
        Self { id }
    }

    pub fn id(&self) -> &InstructionId {
        &self.id
    }

    pub fn describe(&self) -> String {
        self.id.to_string()
    }
}
