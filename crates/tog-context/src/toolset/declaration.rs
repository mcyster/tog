use tog::conversation::{
    Tool as ConversationTool, ToolAvailability, ToolDefinition as ConversationToolDefinition,
    Tools, ToolsetVersion as ConversationToolsetVersion,
};

use super::Toolset;

impl Toolset {
    pub fn declaration(&self) -> Tools {
        let version = ConversationToolsetVersion::try_new(self.version.to_string())
            .expect("the derived toolset version should be valid");
        let tools = self
            .tools
            .iter()
            .map(|tool| {
                ConversationTool::new(
                    ConversationToolDefinition::try_new(
                        tool.name().clone(),
                        tool.description().to_owned(),
                        tool.parameters().clone(),
                        tool.result().clone(),
                    )
                    .expect("tool definitions in a toolset are valid by construction"),
                    ToolAvailability::Immediate,
                )
            })
            .collect();
        Tools::new(version, tools)
    }
}
