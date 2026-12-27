use std::fs;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::str::FromStr;

mod staged_asset;

#[cfg(test)]
mod tests;

use tog_conversation::{
    Asset, AssetId, AssetStore, AssetStoreError, AssetStoreLoadError, MimeType,
};

use crate::private_directory;

use self::staged_asset::StagedAsset;

const ASSETS_DIRECTORY_NAME: &str = "assets";
const METADATA_FILE_NAME: &str = "metadata.json";
const CONTENT_FILE_NAME: &str = "content";

pub struct FileAssetStore {
    root_directory: PathBuf,
}

impl AssetStore for FileAssetStore {
    fn create(
        &self,
        name: String,
        mime_type: MimeType,
        content: Box<dyn Read>,
    ) -> Result<Asset, AssetStoreError> {
        let asset_id = AssetId::new();
        let assets_directory = self.root_directory.join(ASSETS_DIRECTORY_NAME);
        let staged_asset =
            StagedAsset::stage(&assets_directory, asset_id, &name, &mime_type, content)?;
        let byte_size = staged_asset.byte_size();
        staged_asset.publish(&assets_directory)?;
        Ok(Asset::new(asset_id, name, mime_type, byte_size))
    }

    fn get(&self, asset_id: AssetId) -> Result<Asset, AssetStoreLoadError> {
        let asset_directory = self.asset_directory(asset_id);
        match fs::metadata(&asset_directory) {
            Ok(metadata) if metadata.is_dir() => {
                read_committed_asset(&asset_directory, asset_id).map_err(AssetStoreLoadError::from)
            }
            Ok(_) => Err(AssetStoreLoadError::NotFound(asset_id)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Err(AssetStoreLoadError::NotFound(asset_id))
            }
            Err(error) => Err(AssetStoreLoadError::from(error)),
        }
    }

    fn read(&self, asset_id: AssetId) -> Result<Box<dyn Read>, AssetStoreLoadError> {
        self.get(asset_id)?;
        let content_path = self.asset_directory(asset_id).join(CONTENT_FILE_NAME);
        match File::open(&content_path) {
            Ok(content) => Ok(Box::new(content) as Box<dyn Read>),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Err(AssetStoreLoadError::Store(AssetStoreError::CorruptData))
            }
            Err(error) => Err(AssetStoreLoadError::from(error)),
        }
    }

    fn list(&self) -> Result<Vec<Asset>, AssetStoreError> {
        let assets_directory = self.root_directory.join(ASSETS_DIRECTORY_NAME);
        let mut assets = Vec::new();
        for directory_entry in fs::read_dir(&assets_directory)? {
            let directory_entry = directory_entry?;
            if !directory_entry.file_type()?.is_dir() {
                continue;
            }
            let Some(asset_id) = directory_asset_id(&directory_entry.path()) else {
                continue;
            };
            let asset = read_committed_asset(&self.asset_directory(asset_id), asset_id)?;
            assets.push(asset);
        }
        assets.sort_unstable_by_key(|asset| asset.id().to_string());
        Ok(assets)
    }
}

impl FileAssetStore {
    pub fn new(root_directory: PathBuf) -> io::Result<Self> {
        private_directory::create(&root_directory)?;
        private_directory::create(&root_directory.join(ASSETS_DIRECTORY_NAME))?;
        Ok(Self { root_directory })
    }

    fn asset_directory(&self, asset_id: AssetId) -> PathBuf {
        self.root_directory
            .join(ASSETS_DIRECTORY_NAME)
            .join(asset_id.to_string())
    }
}

fn read_committed_asset(
    asset_directory: &Path,
    expected_asset_id: AssetId,
) -> Result<Asset, AssetStoreError> {
    let metadata_path = asset_directory.join(METADATA_FILE_NAME);
    let bytes = match fs::read(&metadata_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(AssetStoreError::CorruptData);
        }
        Err(error) => return Err(AssetStoreError::from(error)),
    };
    let asset = serde_json::from_slice::<Asset>(&bytes)
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid asset metadata: {error}"),
            )
        })
        .map_err(AssetStoreError::from)?;
    if asset.id() != expected_asset_id {
        return Err(AssetStoreError::CorruptData);
    }
    Ok(asset)
}

fn directory_asset_id(directory_path: &Path) -> Option<AssetId> {
    directory_path
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .and_then(|file_name_text| AssetId::from_str(file_name_text).ok())
}
