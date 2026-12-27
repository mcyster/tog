mod construction;
mod definition;
#[cfg(test)]
mod tests;

use serde::Serialize;

use crate::tool::{Tool, ToolDefinition, ToolName};

pub trait Toolset: Send + Sync {
    fn definition(&self) -> &ToolsetDefinition;

    fn get(&self, name: &ToolName) -> Option<&dyn Tool>;
}

pub struct StaticToolset {
    tools: Vec<Box<dyn Tool>>,
    definition: ToolsetDefinition,
}

impl Toolset for StaticToolset {
    fn definition(&self) -> &ToolsetDefinition {
        &self.definition
    }

    fn get(&self, name: &ToolName) -> Option<&dyn Tool> {
        self.tools
            .iter()
            .find(|tool| tool.definition().name() == name)
            .map(|tool| tool.as_ref())
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ToolsetVersion(String);

#[derive(Clone, Debug, PartialEq, Serialize)]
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
