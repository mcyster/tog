use std::collections::HashSet;
use std::error::Error;
use std::fmt::{Display, Formatter};

use sha2::{Digest, Sha256};

use super::{DiscoveryError, Tool, Toolset, ToolsetVersion};
use tog::conversation::ToolDefinition as ConversationToolDefinition;

impl Toolset {
    pub fn try_new(
        tools: Vec<Box<dyn Tool>>,
        provenance: Vec<String>,
    ) -> Result<Self, DiscoveryError> {
        ensure_unique_names(&tools)?;
        ensure_valid_definitions(&tools)?;
        let mut provenance = provenance;
        provenance.sort();
        provenance.dedup();
        let version = derive_version(&tools, &provenance);
        Ok(Self {
            tools,
            provenance,
            version,
        })
    }

    pub(crate) fn into_parts(self) -> (Vec<Box<dyn Tool>>, Vec<String>) {
        (self.tools, self.provenance)
    }
}

impl ToolsetVersion {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for ToolsetVersion {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

fn ensure_unique_names(tools: &[Box<dyn Tool>]) -> Result<(), DiscoveryError> {
    let mut seen = HashSet::new();
    for tool in tools {
        if !seen.insert(tool.definition().name()) {
            return Err(DiscoveryError::DuplicateToolName {
                name: tool.definition().name().clone(),
            });
        }
    }
    Ok(())
}

fn ensure_valid_definitions(tools: &[Box<dyn Tool>]) -> Result<(), DiscoveryError> {
    for tool in tools {
        let definition = tool.definition();
        ConversationToolDefinition::try_new(
            definition.name().clone(),
            definition.description().map(str::to_owned),
            definition.input_schema().clone(),
            definition.output_schema().cloned(),
        )
        .map_err(|reason| DiscoveryError::InvalidDefinition {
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

impl Display for DiscoveryError {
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

impl Error for DiscoveryError {}
