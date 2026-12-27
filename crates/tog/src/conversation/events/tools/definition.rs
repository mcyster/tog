use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

use schemars::Schema;
use serde::de::Error as DeserializeError;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{
    InvalidToolDefinition, InvalidToolsetVersion, ToolDefinition, ToolName, ToolsetVersion,
};

impl ToolName {
    pub fn try_new(unvalidated_name: String) -> Result<Self, InvalidToolDefinition> {
        let normalized_name = unvalidated_name.trim();
        if normalized_name.is_empty() {
            return Err(InvalidToolDefinition::EmptyToolName);
        }
        Ok(Self(normalized_name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for ToolName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl FromStr for ToolName {
    type Err = InvalidToolDefinition;

    fn from_str(unvalidated_name: &str) -> Result<Self, Self::Err> {
        Self::try_new(unvalidated_name.to_owned())
    }
}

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

impl<'de> Deserialize<'de> for ToolName {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        let unvalidated_name = String::deserialize(deserializer)?;
        Self::try_new(unvalidated_name).map_err(DeserializerType::Error::custom)
    }
}

impl ToolDefinition {
    pub fn try_new(
        name: ToolName,
        description: Option<String>,
        input_schema: Schema,
        output_schema: Option<Schema>,
    ) -> Result<Self, InvalidToolDefinition> {
        let definition = Self {
            name,
            input_schema,
            output_schema,
            description,
            _meta: None,
            extra: BTreeMap::new(),
        };
        definition.ensure_valid()?;
        Ok(definition)
    }

    pub fn name(&self) -> &ToolName {
        &self.name
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub fn input_schema(&self) -> &Schema {
        &self.input_schema
    }

    #[allow(dead_code)]
    pub fn output_schema(&self) -> Option<&Schema> {
        self.output_schema.as_ref()
    }

    #[allow(dead_code)]
    pub fn meta(&self) -> Option<&BTreeMap<String, Value>> {
        self._meta.as_ref()
    }

    #[allow(dead_code)]
    pub fn extra(&self) -> &BTreeMap<String, Value> {
        &self.extra
    }

    pub(crate) fn ensure_valid(&self) -> Result<(), InvalidToolDefinition> {
        if let Some(description) = &self.description
            && description.trim().is_empty()
        {
            return Err(InvalidToolDefinition::EmptyDescription);
        }
        if !input_schema_describes_object(&self.input_schema) {
            return Err(InvalidToolDefinition::InputSchemaNotObject);
        }
        Ok(())
    }
}

fn input_schema_describes_object(schema: &Schema) -> bool {
    schema.as_value().get("type").and_then(Value::as_str) == Some("object")
}

impl Display for InvalidToolDefinition {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyToolName => write!(formatter, "tool name must not be empty"),
            Self::EmptyDescription => write!(formatter, "tool description must not be empty"),
            Self::InputSchemaNotObject => {
                write!(formatter, "tool input schema must describe a JSON object")
            }
        }
    }
}

impl Error for InvalidToolDefinition {}

impl Display for InvalidToolsetVersion {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyVersion => write!(formatter, "toolset version must not be empty"),
        }
    }
}

impl Error for InvalidToolsetVersion {}
