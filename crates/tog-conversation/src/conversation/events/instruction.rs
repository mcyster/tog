use std::collections::HashSet;
use std::error::Error;
use std::fmt::{Display, Formatter};

use serde::de::Error as DeserializeError;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Instruction {
    source: String,
    content: String,
}

#[derive(Deserialize)]
struct InstructionSchema {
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
        Self::try_new(schema.source, schema.content).map_err(DeserializerType::Error::custom)
    }
}

impl Instruction {
    pub fn try_new(source: String, content: String) -> Result<Self, InvalidInstruction> {
        let instruction = Self {
            source: source.trim().to_owned(),
            content,
        };
        instruction.ensure_valid()?;
        Ok(instruction)
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn content(&self) -> &str {
        &self.content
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

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct InstructionSet {
    instructions: Vec<Instruction>,
}

#[derive(Deserialize)]
struct InstructionSetSchema {
    instructions: Vec<Instruction>,
}

impl<'de> Deserialize<'de> for InstructionSet {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        let schema = InstructionSetSchema::deserialize(deserializer)?;
        Self::try_new(schema.instructions).map_err(DeserializerType::Error::custom)
    }
}

impl InstructionSet {
    pub fn try_new(instructions: Vec<Instruction>) -> Result<Self, InvalidInstructionSet> {
        ensure_unique_sources(&instructions)?;
        Ok(Self { instructions })
    }

    pub fn instructions(&self) -> &[Instruction] {
        &self.instructions
    }

    pub fn describe(&self) -> String {
        self.instructions
            .iter()
            .map(|instruction| instruction.source())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn ensure_unique_sources(instructions: &[Instruction]) -> Result<(), InvalidInstructionSet> {
    let mut seen = HashSet::new();
    for instruction in instructions {
        if !seen.insert(instruction.source()) {
            return Err(InvalidInstructionSet::DuplicateSource {
                source: instruction.source().to_owned(),
            });
        }
    }
    Ok(())
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidInstructionSet {
    DuplicateSource { source: String },
}

impl Display for InvalidInstructionSet {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateSource { source } => {
                write!(formatter, "instruction set repeats the source {source}")
            }
        }
    }
}

impl Error for InvalidInstructionSet {}
