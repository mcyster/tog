use std::error::Error;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

use serde::de::Error as DeserializeError;
use serde::{Deserialize, Deserializer, Serialize};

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

#[cfg(test)]
mod tests;
