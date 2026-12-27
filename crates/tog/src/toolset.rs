mod construction;
mod definition;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

use crate::tool::{InvalidToolDefinition, Tool, ToolDefinition, ToolName};

/// An immutable collection of tools with a derived version.
///
/// An individual tool is meaningful without a toolset, and a toolset is
/// meaningful regardless of how its tools were discovered or assembled.
/// Toolsets are constructed from individual tools (with implementation
/// provenance) and from other toolsets; composition is part of construction.
pub struct Toolset {
    tools: Vec<Box<dyn Tool>>,
    provenance: Vec<String>,
    definition: ToolsetDefinition,
}

/// The version of a toolset, derived from its complete definitions and
/// available provenance. Versioning is the responsibility of the code that
/// supplies and assembles the tools.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ToolsetVersion(String);

/// The portable description of a toolset: its version and tool definitions.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ToolsetDefinition {
    version: ToolsetVersion,
    tools: Vec<ToolDefinition>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidToolset {
    DuplicateToolName { name: ToolName },
    InvalidDefinition { name: ToolName, reason: String },
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidToolsetVersion {
    EmptyVersion,
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidToolsetDefinition {
    Definition(InvalidToolDefinition),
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
