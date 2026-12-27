use std::collections::HashSet;
use std::error::Error;
use std::fmt::{Display, Formatter};

use sha2::{Digest, Sha256};

use super::{InvalidToolset, Toolset, ToolsetDefinition, ToolsetVersion};
use crate::tool::Tool;

impl Toolset {
    /// Constructs a toolset from individual tools and the implementation
    /// provenance of the code supplying them. Tool names must be unique,
    /// definitions must be valid, and the version is derived deterministically
    /// from the complete definitions and provenance.
    pub fn try_new(
        tools: Vec<Box<dyn Tool>>,
        provenance: Vec<String>,
    ) -> Result<Self, InvalidToolset> {
        ensure_unique_names(&tools)?;
        ensure_valid_definitions(&tools)?;
        let mut provenance = provenance;
        provenance.sort();
        provenance.dedup();
        let version = derive_version(&tools, &provenance);
        let definitions = tools.iter().map(|tool| tool.definition().clone()).collect();
        Ok(Self {
            tools,
            provenance,
            definition: ToolsetDefinition {
                version,
                tools: definitions,
            },
        })
    }

    /// Combines toolsets into one, preserving the constituent provenance.
    /// Duplicate names and invalid definitions are rejected, and the combined
    /// version derives from the combined definitions and provenance.
    pub fn try_combine(toolsets: Vec<Toolset>) -> Result<Self, InvalidToolset> {
        let mut tools = Vec::new();
        let mut provenance = Vec::new();
        for toolset in toolsets {
            tools.extend(toolset.tools);
            provenance.extend(toolset.provenance);
        }
        Self::try_new(tools, provenance)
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

fn ensure_valid_definitions(tools: &[Box<dyn Tool>]) -> Result<(), InvalidToolset> {
    for tool in tools {
        let definition = tool.definition();
        crate::tool::ToolDefinition::try_new(
            definition.name().clone(),
            definition.description().map(str::to_owned),
            definition.input_schema().clone(),
            definition.output_schema().cloned(),
        )
        .map_err(|reason| InvalidToolset::InvalidDefinition {
            name: definition.name().clone(),
            reason: reason.to_string(),
        })?;
    }
    Ok(())
}

fn derive_version(tools: &[Box<dyn Tool>], provenance: &[String]) -> ToolsetVersion {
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
    for item in provenance {
        digest.update(item.as_bytes());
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
            Self::InvalidDefinition { name, reason } => {
                write!(formatter, "invalid definition for tool {name}: {reason}")
            }
        }
    }
}

impl Error for InvalidToolset {}
