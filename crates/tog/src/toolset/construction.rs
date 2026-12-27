use std::collections::HashSet;
use std::error::Error;
use std::fmt::{Display, Formatter};

use sha2::{Digest, Sha256};

use super::{InvalidToolset, Toolset, ToolsetDefinition, ToolsetVersion};
use crate::tool::Tool;

impl Toolset {
    pub fn try_new(tools: Vec<Box<dyn Tool>>) -> Result<Self, InvalidToolset> {
        ensure_unique_names(&tools)?;
        let version = derive_version(&tools);
        let definitions = tools.iter().map(|tool| tool.definition().clone()).collect();
        Ok(Self {
            tools,
            definition: ToolsetDefinition {
                version,
                tools: definitions,
            },
        })
    }

    pub fn try_combine(toolsets: Vec<Toolset>) -> Result<Self, InvalidToolset> {
        let mut tools = Vec::new();
        for toolset in toolsets {
            tools.extend(toolset.tools);
        }
        Self::try_new(tools)
    }
}

fn ensure_unique_names(tools: &[Box<dyn Tool>]) -> Result<(), InvalidToolset> {
    let mut seen = HashSet::new();
    for tool in tools {
        if !seen.insert(tool.definition().name()) {
            return Err(InvalidToolset::DuplicateToolName {
                name: tool.definition().name().clone(),
            });
        }
    }
    Ok(())
}

fn derive_version(tools: &[Box<dyn Tool>]) -> ToolsetVersion {
    let mut definitions = tools
        .iter()
        .map(|tool| {
            serde_json::to_value(tool.definition()).expect("the tool definition should serialize")
        })
        .collect::<Vec<_>>();
    definitions.sort_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));

    let mut digest = Sha256::new();
    for definition in &definitions {
        digest.update(
            serde_json::to_vec(definition).expect("the canonical definition should serialize"),
        );
        digest.update([0]);
    }
    let mut version_text = String::from("toolset_");
    for byte in digest.finalize() {
        version_text.push_str(&format!("{byte:02x}"));
    }
    ToolsetVersion(version_text)
}

impl Display for InvalidToolset {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateToolName { name } => {
                write!(formatter, "duplicate tool name in the toolset: {name}")
            }
        }
    }
}

impl Error for InvalidToolset {}
