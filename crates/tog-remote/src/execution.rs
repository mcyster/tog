#[cfg(test)]
mod tests;

use serde::de::Error as DeserializeError;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use tog_tool::{FailureCategory, OperationFailure, ToolName, Toolset};

pub struct ToolExecutor {
    toolset: Box<dyn Toolset>,
}

impl ToolExecutor {
    pub fn new(toolset: Box<dyn Toolset>) -> Self {
        Self { toolset }
    }

    pub fn toolset_definition(&self) -> &tog_tool::ToolsetDefinition {
        self.toolset.definition()
    }

    pub async fn execute(&self, invocation: ToolInvocation) -> Result<Value, OperationFailure> {
        let tool = self.toolset.get(&invocation.name).ok_or_else(|| {
            OperationFailure::try_new(
                FailureCategory::UnknownTool,
                format!("unknown tool: {}", invocation.name),
                None,
            )
            .expect("the unknown-tool message should be valid")
        })?;
        tool.execute(invocation.arguments).await
    }
}

#[derive(Debug)]
pub struct ToolInvocation {
    name: ToolName,
    arguments: Value,
}

#[derive(Deserialize)]
struct ToolInvocationSchema {
    name: ToolName,
    #[serde(default = "empty_object")]
    arguments: Value,
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

impl<'de> Deserialize<'de> for ToolInvocation {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        let schema = ToolInvocationSchema::deserialize(deserializer)?;
        if !schema.arguments.is_object() {
            return Err(DeserializerType::Error::custom(
                "tool arguments must be a JSON object",
            ));
        }
        Ok(Self {
            name: schema.name,
            arguments: schema.arguments,
        })
    }
}
