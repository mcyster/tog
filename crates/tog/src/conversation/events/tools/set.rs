use std::error::Error;
use std::fmt::{Display, Formatter};

use super::{InvalidTools, Tool, ToolAvailability, ToolDefinition, Tools, ToolsetVersion};

impl Tool {
    pub fn new(definition: ToolDefinition, availability: ToolAvailability) -> Self {
        Self {
            definition,
            availability,
        }
    }

    pub fn definition(&self) -> &ToolDefinition {
        &self.definition
    }

    pub fn availability(&self) -> ToolAvailability {
        self.availability
    }

    pub(crate) fn ensure_valid(&self) -> Result<(), InvalidTools> {
        self.definition
            .ensure_valid()
            .map_err(InvalidTools::Definition)
    }
}

impl Tools {
    pub fn new(version: ToolsetVersion, tools: Vec<Tool>) -> Self {
        Self { version, tools }
    }

    pub fn version(&self) -> &ToolsetVersion {
        &self.version
    }

    pub fn tools(&self) -> &[Tool] {
        &self.tools
    }

    pub fn describe(&self) -> String {
        format!("v{}: {}", self.version, self.describe_tool_names())
    }

    fn describe_tool_names(&self) -> String {
        self.tools
            .iter()
            .map(|tool| {
                let name = tool.definition().name().to_string();
                match tool.availability() {
                    ToolAvailability::Immediate => name,
                    ToolAvailability::Discoverable => format!("{name} (discoverable)"),
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(crate) fn ensure_valid(&self) -> Result<(), InvalidTools> {
        for tool in &self.tools {
            tool.ensure_valid()?;
        }
        Ok(())
    }
}

impl Display for InvalidTools {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Definition(error) => Display::fmt(error, formatter),
        }
    }
}

impl Error for InvalidTools {}
