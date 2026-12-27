use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use super::{ASSETS_DIRECTORY_NAME, FileAssetStore};
use tog::asset_store::{
    Asset, AssetId, AssetStore, AssetStoreError, AssetStoreLoadError, MimeType,
};

fn temporary_store() -> FileAssetStore {
    let directory = std::env::temp_dir().join(format!("tog-asset-test-{}", uuid::Uuid::now_v7()));
    FileAssetStore::new(directory).expect("the asset store should be created")
}

fn write_source(directory: &Path, file_name: &str, bytes: &[u8]) -> PathBuf {
    std::fs::create_dir_all(directory).expect("the source directory should be created");
    let path = directory.join(file_name);
    std::fs::write(&path, bytes).expect("the source file should be written");
    path
}

fn content_reader(source_path: &Path) -> Box<dyn Read> {
    let file = File::open(source_path).expect("the source file should open");
    Box::new(file) as Box<dyn Read>
}

fn asset_name(name: &str) -> String {
    name.to_owned()
}

fn mime_type(mime_type: &str) -> MimeType {
    MimeType::from_str(mime_type).expect("the mime type should be valid")
}

fn read_all(mut content: Box<dyn Read>) -> Vec<u8> {
    let mut bytes = Vec::new();
    content
        .read_to_end(&mut bytes)
        .expect("the asset content should be readable");
    bytes
}

fn source_directory() -> PathBuf {
    std::env::temp_dir().join(format!("tog-asset-source-{}", uuid::Uuid::now_v7()))
}

#[test]
fn creating_an_asset_round_trips_its_metadata_and_content() {
    let store = temporary_store();
    let source_path = write_source(&source_directory(), "hello.txt", b"hello asset");

    let asset = store
        .create(
            asset_name("hello.txt"),
            mime_type("text/plain"),
            content_reader(&source_path),
        )
        .expect("the asset should be created");

    assert_eq!(asset.name(), "hello.txt");
    assert_eq!(asset.mime_type().as_str(), "text/plain");
    assert_eq!(asset.byte_size(), b"hello asset".len() as u64);
    let stored = store
        .get(asset.id())
        .expect("the asset metadata should load");
    assert_eq!(stored.id(), asset.id());
    assert_eq!(stored.name(), "hello.txt");
    assert_eq!(stored.mime_type().as_str(), "text/plain");
    assert_eq!(stored.byte_size(), b"hello asset".len() as u64);
    assert_eq!(
        read_all(
            store
                .read(asset.id())
                .expect("the asset content should open")
        ),
        b"hello asset"
    );
}

#[test]
fn asset_store_preserves_assets_across_reopen() {
    let directory = std::env::temp_dir().join(format!("tog-asset-test-{}", uuid::Uuid::now_v7()));
    let store = FileAssetStore::new(directory.clone()).expect("the asset store should be created");
    let source_path = write_source(&source_directory(), "notes.txt", b"persisted bytes");
    let asset = store
        .create(
            asset_name("notes.txt"),
            mime_type("text/plain"),
            content_reader(&source_path),
        )
        .expect("the asset should be created");

    let reopened = FileAssetStore::new(directory).expect("the asset store should reopen");
    let stored = reopened
        .get(asset.id())
        .expect("the asset metadata should load after reopen");
    assert_eq!(stored.name(), "notes.txt");
    assert_eq!(stored.mime_type().as_str(), "text/plain");
    assert_eq!(stored.byte_size(), b"persisted bytes".len() as u64);
    assert_eq!(
        read_all(
            reopened
                .read(asset.id())
                .expect("the asset content should open")
        ),
        b"persisted bytes"
    );
}

#[test]
fn stored_asset_content_survives_source_changes() {
    let store = temporary_store();
    let source_directory = source_directory();
    let source_path = write_source(&source_directory, "mutable.txt", b"original");
    let asset = store
        .create(
            asset_name("mutable.txt"),
            mime_type("text/plain"),
            content_reader(&source_path),
        )
        .expect("the asset should be created");
    std::fs::write(&source_path, b"changed").expect("the source file should change");

    assert_eq!(
        read_all(
            store
                .read(asset.id())
                .expect("the asset content should open")
        ),
        b"original"
    );
}

#[test]
fn asset_store_allows_duplicate_names() {
    let store = temporary_store();
    let source_directory = source_directory();
    let first_path = write_source(&source_directory, "same.txt", b"first");
    let second_path = write_source(&source_directory, "same-again.txt", b"first");
    let first_asset = store
        .create(
            asset_name("same.txt"),
            mime_type("text/plain"),
            content_reader(&first_path),
        )
        .expect("the first asset should be created");
    let second_asset = store
        .create(
            asset_name("same.txt"),
            mime_type("text/plain"),
            content_reader(&second_path),
        )
        .expect("the second asset should be created");

    assert_ne!(first_asset.id(), second_asset.id());
    let assets = store.list().expect("the assets should list");
    assert_eq!(
        assets
            .iter()
            .filter(|asset| asset.name() == "same.txt")
            .count(),
        2
    );
}

#[test]
fn asset_store_reports_missing_assets() {
    let store = temporary_store();

    let missing_id = AssetId::new();
    assert!(matches!(
        store.get(missing_id),
        Err(AssetStoreLoadError::NotFound(_))
    ));
    assert!(matches!(
        store.read(missing_id),
        Err(AssetStoreLoadError::NotFound(_))
    ));
}

#[test]
fn asset_store_rejects_an_incomplete_staging_write_in_listings() {
    let store = temporary_store();
    let source_path = write_source(&source_directory(), "committed.txt", b"committed");
    let asset = store
        .create(
            asset_name("committed.txt"),
            mime_type("text/plain"),
            content_reader(&source_path),
        )
        .expect("the committed asset should be created");
    let assets_directory = store.asset_directory(asset.id());
    let assets_parent = assets_directory
        .parent()
        .expect("the assets directory should exist");
    let staging_name = format!(".tmp-{}", uuid::Uuid::now_v7().simple());
    let staging_directory = assets_parent.join(&staging_name);
    std::fs::create_dir_all(&staging_directory).expect("the staging directory should be created");
    std::fs::write(staging_directory.join("content"), b"partial")
        .expect("the partial content should be written");

    let assets = store.list().expect("the assets should list");
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0].id(), asset.id());
}

#[test]
fn asset_store_discards_invalid_metadata_as_corruption() {
    let store = temporary_store();
    let asset_id = AssetId::new();
    let asset_directory = store.asset_directory(asset_id);
    std::fs::create_dir_all(&asset_directory).expect("the asset directory should be created");
    std::fs::write(asset_directory.join("metadata.json"), b"not json")
        .expect("the corrupt metadata should be written");

    assert!(matches!(
        store.get(asset_id),
        Err(AssetStoreLoadError::Store(AssetStoreError::CorruptData))
    ));
    let error = store
        .list()
        .expect_err("corrupt metadata should fail the listing");
    assert!(matches!(error, AssetStoreError::CorruptData));
}

#[test]
fn asset_store_reports_missing_metadata_as_corruption() {
    let store = temporary_store();
    let asset_id = AssetId::new();
    std::fs::create_dir_all(store.asset_directory(asset_id))
        .expect("the asset directory should be created");

    assert!(matches!(
        store.get(asset_id),
        Err(AssetStoreLoadError::Store(AssetStoreError::CorruptData))
    ));
    let error = store
        .list()
        .expect_err("missing metadata should fail the listing");
    assert!(matches!(error, AssetStoreError::CorruptData));
}

#[test]
fn asset_store_reports_wrong_asset_id_in_metadata_as_corruption() {
    let store = temporary_store();
    let asset_id = AssetId::new();
    let asset_directory = store.asset_directory(asset_id);
    std::fs::create_dir_all(&asset_directory).expect("the asset directory should be created");
    let other_asset = Asset::new(
        AssetId::new(),
        "other.txt".to_owned(),
        mime_type("text/plain"),
        0,
    );
    let metadata = serde_json::to_vec(&other_asset).expect("the metadata should serialize");
    std::fs::write(asset_directory.join("metadata.json"), metadata)
        .expect("the mismatched metadata should be written");

    assert!(matches!(
        store.get(asset_id),
        Err(AssetStoreLoadError::Store(AssetStoreError::CorruptData))
    ));
}

#[test]
fn asset_store_reports_missing_content_as_corruption() {
    let store = temporary_store();
    let source_path = write_source(&source_directory(), "content.txt", b"content");
    let asset = store
        .create(
            asset_name("content.txt"),
            mime_type("text/plain"),
            content_reader(&source_path),
        )
        .expect("the asset should be created");
    std::fs::remove_file(store.asset_directory(asset.id()).join("content"))
        .expect("the content file should be removed");

    assert!(matches!(
        store.read(asset.id()),
        Err(AssetStoreLoadError::Store(AssetStoreError::CorruptData))
    ));
}

struct FailingReader;

impl Read for FailingReader {
    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("simulated read failure"))
    }
}

#[test]
fn asset_store_failed_write_leaves_no_committed_asset_or_staging_directory() {
    let store = temporary_store();

    let error = store
        .create(
            asset_name("broken.txt"),
            mime_type("text/plain"),
            Box::new(FailingReader),
        )
        .expect_err("the write should fail");
    assert!(matches!(error, AssetStoreError::Io(_)));

    let assets = store.list().expect("the assets should list");
    assert!(assets.is_empty());

    let assets_directory = store.root_directory.join(ASSETS_DIRECTORY_NAME);
    let leftover_staging_directories = std::fs::read_dir(&assets_directory)
        .expect("the assets directory should be readable")
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".tmp-"))
        .count();
    assert_eq!(
        leftover_staging_directories, 0,
        "the staging directory should be cleaned up"
    );
}
