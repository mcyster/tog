mod asset;
mod error;
mod id;
mod mime_type;

use std::io::{self, Read};

pub use asset::Asset;
pub use id::{AssetId, InvalidAssetId};
pub use mime_type::{InvalidMimeType, MimeType};

pub trait AssetStore {
    fn create(
        &self,
        name: String,
        mime_type: MimeType,
        content: Box<dyn Read>,
    ) -> Result<Asset, AssetStoreError>;

    fn get(&self, id: AssetId) -> Result<Asset, AssetStoreLoadError>;

    fn read(&self, id: AssetId) -> Result<Box<dyn Read>, AssetStoreLoadError>;

    fn list(&self) -> Result<Vec<Asset>, AssetStoreError>;
}

#[derive(Debug)]
pub enum AssetStoreError {
    Io(io::Error),
    CorruptData,
}

#[derive(Debug)]
pub enum AssetStoreLoadError {
    NotFound(AssetId),
    Store(AssetStoreError),
}
