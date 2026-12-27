use tog::conversation::{
    Tool as ConversationTool, ToolAvailability, Tools, ToolsetVersion as ConversationToolsetVersion,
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
                ConversationTool::new(tool.definition().clone(), ToolAvailability::Immediate)
            })
            .collect();
        Tools::new(version, tools)
    }
}
