mod construction;
mod definition;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

use crate::tool::{Tool, ToolDefinition, ToolName};

pub struct Toolset {
    tools: Vec<Box<dyn Tool>>,
    definition: ToolsetDefinition,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ToolsetVersion(String);

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ToolsetDefinition {
    version: ToolsetVersion,
    tools: Vec<ToolDefinition>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidToolset {
    DuplicateToolName { name: ToolName },
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidToolsetVersion {
    EmptyVersion,
}

impl Toolset {
    pub fn version(&self) -> &ToolsetVersion {
        self.definition.version()
    }

    pub fn tools(&self) -> impl Iterator<Item = &dyn Tool> {
        self.tools.iter().map(|tool| tool.as_ref())
    }

    pub fn get(&self, name: &ToolName) -> Option<&dyn Tool> {
        self.tools
            .iter()
            .find(|tool| tool.definition().name() == name)
            .map(|tool| tool.as_ref())
    }

    pub fn definition(&self) -> &ToolsetDefinition {
        &self.definition
    }
}
