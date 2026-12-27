use futures_util::FutureExt;
use futures_util::future::BoxFuture;

use super::{CompositeToolProvider, DiscoveryError, ToolProvider, Toolset};

impl CompositeToolProvider {
    pub fn new(providers: Vec<Box<dyn ToolProvider>>) -> Self {
        Self { providers }
    }
}

impl ToolProvider for CompositeToolProvider {
    fn tools<'discovery>(
        &'discovery self,
    ) -> BoxFuture<'discovery, Result<Toolset, DiscoveryError>> {
        async move {
            let mut tools = Vec::new();
            let mut provenance = Vec::new();
            for provider in &self.providers {
                let toolset = provider.tools().await?;
                let (member_tools, member_provenance) = toolset.into_parts();
                tools.extend(member_tools);
                provenance.extend(member_provenance);
            }
            Toolset::try_new(tools, provenance)
        }
        .boxed()
    }
}
