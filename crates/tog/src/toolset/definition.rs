use std::error::Error;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

use serde::de::Error as DeserializeError;
use serde::{Deserialize, Deserializer};

use super::{InvalidToolsetDefinition, InvalidToolsetVersion, ToolsetDefinition, ToolsetVersion};

impl ToolsetVersion {
    pub fn try_new(unvalidated_version: String) -> Result<Self, InvalidToolsetVersion> {
        if unvalidated_version.trim().is_empty() {
            return Err(InvalidToolsetVersion::EmptyVersion);
        }
        Ok(Self(unvalidated_version))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for ToolsetVersion {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl FromStr for ToolsetVersion {
    type Err = InvalidToolsetVersion;

    fn from_str(unvalidated_version: &str) -> Result<Self, Self::Err> {
        Self::try_new(unvalidated_version.to_owned())
    }
}

impl<'de> Deserialize<'de> for ToolsetVersion {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        let unvalidated_version = String::deserialize(deserializer)?;
        Self::try_new(unvalidated_version).map_err(DeserializerType::Error::custom)
    }
}

impl ToolsetDefinition {
    pub fn new(version: ToolsetVersion, tools: Vec<crate::tool::ToolDefinition>) -> Self {
        Self { version, tools }
    }

    pub fn version(&self) -> &ToolsetVersion {
        &self.version
    }

    pub fn tools(&self) -> &[crate::tool::ToolDefinition] {
        &self.tools
    }

    pub fn describe(&self) -> String {
        format!("v{}: {}", self.version, self.describe_tool_names())
    }

    fn describe_tool_names(&self) -> String {
        self.tools
            .iter()
            .map(|definition| definition.name().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(crate) fn ensure_valid(&self) -> Result<(), InvalidToolsetDefinition> {
        for definition in &self.tools {
            definition
                .ensure_valid()
                .map_err(InvalidToolsetDefinition::Definition)?;
        }
        Ok(())
    }
}

impl Display for InvalidToolsetVersion {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyVersion => write!(formatter, "toolset version must not be empty"),
        }
    }
}

impl Error for InvalidToolsetVersion {}

impl Display for InvalidToolsetDefinition {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Definition(error) => Display::fmt(error, formatter),
        }
    }
}

impl Error for InvalidToolsetDefinition {}
