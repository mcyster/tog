#[cfg(test)]
mod tests;

use crate::random::url_safe_token;

const SECRET_BYTE_LENGTH: usize = 32;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapabilitySecret(String);

impl CapabilitySecret {
    pub fn generate() -> Self {
        Self(url_safe_token(SECRET_BYTE_LENGTH))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}
