use std::error::Error;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

use serde::de::Error as DeserializeError;
use serde::{Deserialize, Deserializer, Serialize};

use super::AssetId;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct MimeType(String);

impl MimeType {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for MimeType {
    type Err = InvalidMimeType;

    fn from_str(unvalidated_value: &str) -> Result<Self, Self::Err> {
        if unvalidated_value.trim().is_empty() {
            return Err(InvalidMimeType);
        }
        Ok(Self(unvalidated_value.to_owned()))
    }
}

impl<'de> Deserialize<'de> for MimeType {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        let unvalidated_value = String::deserialize(deserializer)?;
        Self::from_str(&unvalidated_value).map_err(DeserializerType::Error::custom)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct InvalidMimeType;

impl Display for InvalidMimeType {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "mime type must not be empty")
    }
}

impl Error for InvalidMimeType {}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct AssetMetadata {
    id: AssetId,
    name: String,
    mime_type: MimeType,
    byte_size: u64,
}

impl AssetMetadata {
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
