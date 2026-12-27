use std::fs;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use tog::asset_store::{Asset, AssetId, AssetStoreError, MimeType};

use crate::private_directory;

use super::{CONTENT_FILE_NAME, METADATA_FILE_NAME};

pub(super) struct StagedAsset {
    staging_directory: PathBuf,
    asset_id: AssetId,
    byte_size: u64,
}

impl StagedAsset {
    pub(super) fn stage(
        assets_directory: &Path,
        asset_id: AssetId,
        name: &str,
        mime_type: &MimeType,
        mut content: Box<dyn Read>,
    ) -> Result<Self, AssetStoreError> {
        let staging_directory =
            assets_directory.join(format!(".tmp-{}", uuid::Uuid::now_v7().simple()));
        let mut staged_asset = Self {
            staging_directory,
            asset_id,
            byte_size: 0,
        };
        private_directory::create(&staged_asset.staging_directory)?;
        let mut content_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(staged_asset.staging_directory.join(CONTENT_FILE_NAME))?;
        staged_asset.byte_size = io::copy(&mut content, &mut content_file)?;
        content_file.sync_all()?;
        let asset = Asset::new(
            asset_id,
            name.to_owned(),
            mime_type.clone(),
            staged_asset.byte_size,
        );
        write_metadata_file(
            &staged_asset.staging_directory.join(METADATA_FILE_NAME),
            &asset,
        )?;
        File::open(&staged_asset.staging_directory)?.sync_all()?;
        Ok(staged_asset)
    }

    pub(super) fn publish(self, assets_directory: &Path) -> Result<(), AssetStoreError> {
        let asset_directory = assets_directory.join(self.asset_id.to_string());
        fs::rename(&self.staging_directory, &asset_directory).map_err(AssetStoreError::from)?;
        File::open(assets_directory)?.sync_all()?;
        Ok(())
    }

    pub(super) fn byte_size(&self) -> u64 {
        self.byte_size
    }
}

impl Drop for StagedAsset {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.staging_directory).ok();
    }
}

fn write_metadata_file(metadata_path: &Path, asset: &Asset) -> io::Result<()> {
    let mut metadata_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(metadata_path)?;
    serde_json::to_writer(&mut metadata_file, asset).map_err(io::Error::other)?;
    metadata_file.sync_all()
}
