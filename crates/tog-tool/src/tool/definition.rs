use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

use schemars::Schema;
use serde::de::Error as DeserializeError;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{InvalidToolDefinition, ToolDefinition, ToolName};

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

#[derive(Deserialize)]
struct ToolDefinitionSchema {
    name: ToolName,
    #[serde(rename = "inputSchema")]
    input_schema: Schema,
    #[serde(rename = "outputSchema", default)]
    output_schema: Option<Schema>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, rename = "_meta")]
    _meta: Option<BTreeMap<String, Value>>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl<'de> Deserialize<'de> for ToolDefinition {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        let schema = ToolDefinitionSchema::deserialize(deserializer)?;
        let definition = Self {
            name: schema.name,
            input_schema: schema.input_schema,
            output_schema: schema.output_schema,
            description: schema.description,
            _meta: schema._meta,
            extra: schema.extra,
        };
        definition
            .ensure_valid()
            .map_err(DeserializerType::Error::custom)?;
        Ok(definition)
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
