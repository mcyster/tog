mod composite;
mod construction;
mod declaration;
#[cfg(test)]
mod tests;

use futures_util::future::BoxFuture;
use schemars::Schema;
use serde_json::Value;

use tog::conversation::{OperationFailure, ToolName};

pub struct Toolset {
    tools: Vec<Box<dyn Tool>>,
    provenance: Vec<String>,
    version: ToolsetVersion,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolsetVersion(String);

pub trait ToolDefinition: Send + Sync {
    fn name(&self) -> &ToolName;

    fn description(&self) -> &str;

    fn parameters(&self) -> &Schema;

    fn result(&self) -> &Schema;
}

pub trait Tool: ToolDefinition {
    fn execute<'execute>(
        &'execute self,
        arguments: Value,
    ) -> BoxFuture<'execute, Result<Value, OperationFailure>>;
}

pub trait ToolProvider: Send + Sync {
    fn tools<'discovery>(
        &'discovery self,
    ) -> BoxFuture<'discovery, Result<Toolset, DiscoveryError>>;
}

pub struct CompositeToolProvider {
    providers: Vec<Box<dyn ToolProvider>>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum DiscoveryError {
    DuplicateToolName { name: ToolName },
    InvalidDefinition { name: ToolName, reason: String },
}

impl Toolset {
    pub fn version(&self) -> &ToolsetVersion {
        &self.version
    }

    pub fn tools(&self) -> impl Iterator<Item = &dyn Tool> {
        self.tools.iter().map(|tool| tool.as_ref())
    }

    pub fn get(&self, name: &ToolName) -> Option<&dyn Tool> {
        self.tools
            .iter()
            .find(|tool| tool.name() == name)
            .map(|tool| tool.as_ref())
    }
}
