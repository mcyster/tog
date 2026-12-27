use serde::{Deserialize, Serialize};

use crate::asset_store::{AssetId, MimeType};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct Asset {
    id: AssetId,
    name: String,
    mime_type: MimeType,
    byte_size: u64,
}

impl Asset {
    pub fn new(id: AssetId, name: String, mime_type: MimeType, byte_size: u64) -> Self {
        Self {
            id,
            name,
            mime_type,
            byte_size,
        }
    }

    pub fn id(&self) -> AssetId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn mime_type(&self) -> &MimeType {
        &self.mime_type
    }

    pub fn byte_size(&self) -> u64 {
        self.byte_size
    }
}

#[cfg(test)]
mod tests;
