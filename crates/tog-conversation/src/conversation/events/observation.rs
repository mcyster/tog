use std::error::Error;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

use serde::de::Error as DeserializeError;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ObservationSource(String);

impl ObservationSource {
    pub fn try_new(unvalidated_source: String) -> Result<Self, InvalidObservationSource> {
        let normalized_source = unvalidated_source.trim();
        if normalized_source.is_empty() {
            return Err(InvalidObservationSource::Empty);
        }
        Ok(Self(normalized_source.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for ObservationSource {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl FromStr for ObservationSource {
    type Err = InvalidObservationSource;

    fn from_str(unvalidated_source: &str) -> Result<Self, Self::Err> {
        Self::try_new(unvalidated_source.to_owned())
    }
}

impl<'de> Deserialize<'de> for ObservationSource {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        let unvalidated_source = String::deserialize(deserializer)?;
        Self::try_new(unvalidated_source).map_err(DeserializerType::Error::custom)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidObservationSource {
    Empty,
}

impl Display for InvalidObservationSource {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(formatter, "observation source must not be empty"),
        }
    }
}

impl Error for InvalidObservationSource {}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Observation {
    source: ObservationSource,
    content: String,
}

#[derive(Deserialize)]
struct ObservationSchema {
    source: ObservationSource,
    content: String,
}

impl<'de> Deserialize<'de> for Observation {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        let schema = ObservationSchema::deserialize(deserializer)?;
        Self::try_new(schema.source, schema.content).map_err(DeserializerType::Error::custom)
    }
}

impl Observation {
    pub fn try_new(source: ObservationSource, content: String) -> Result<Self, InvalidObservation> {
        let observation = Self { source, content };
        observation.ensure_valid()?;
        Ok(observation)
    }

    pub fn source(&self) -> &ObservationSource {
        &self.source
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn describe(&self) -> String {
        self.source.to_string()
    }

    pub(crate) fn ensure_valid(&self) -> Result<(), InvalidObservation> {
        if self.content.trim().is_empty() {
            return Err(InvalidObservation::EmptyContent);
        }
        Ok(())
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidObservation {
    EmptyContent,
}

impl Display for InvalidObservation {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyContent => write!(formatter, "observation content must not be empty"),
        }
    }
}

impl Error for InvalidObservation {}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ObservationRemoval {
    source: ObservationSource,
}

impl ObservationRemoval {
    pub fn new(source: ObservationSource) -> Self {
        Self { source }
    }

    pub fn source(&self) -> &ObservationSource {
        &self.source
    }

    pub fn describe(&self) -> String {
        self.source.to_string()
    }
}
