use std::str::FromStr;

use super::{Asset, AssetId};
use crate::asset_store::MimeType;

#[test]
fn asset_serializes_with_snake_case_fields() {
    let asset = Asset::new(
        AssetId::new(),
        "screenshot.png".to_owned(),
        MimeType::from_str("image/png").expect("the mime type should be valid"),
        1234,
    );

    let serialized = serde_json::to_value(&asset).expect("the asset should serialize");
    assert_eq!(serialized["byte_size"].as_u64(), Some(1234));
    assert_eq!(serialized["name"].as_str(), Some("screenshot.png"));
    assert_eq!(serialized["mime_type"].as_str(), Some("image/png"));
    assert!(serialized["id"].as_str().is_some());
}

#[test]
fn asset_round_trips_and_preserves_observed_size() {
    let asset_id = AssetId::new();
    let asset = Asset::new(
        asset_id,
        "screenshot.png".to_owned(),
        MimeType::from_str("image/png").expect("the mime type should be valid"),
        1234,
    );

    let serialized = serde_json::to_value(&asset).expect("the asset should serialize");
    let deserialized: Asset =
        serde_json::from_value(serialized.clone()).expect("the asset should deserialize");

    assert_eq!(deserialized, asset);
    assert_eq!(deserialized.id(), asset_id);
    assert_eq!(deserialized.name(), "screenshot.png");
    assert_eq!(deserialized.mime_type().as_str(), "image/png");
    assert_eq!(deserialized.byte_size(), 1234);
}

#[test]
fn asset_serializes_an_octet_stream_fallback() {
    let asset = Asset::new(
        AssetId::new(),
        "notes.txt".to_owned(),
        MimeType::from_str("application/octet-stream").expect("the mime type should be valid"),
        0,
    );

    let serialized = serde_json::to_value(&asset).expect("the asset should serialize");
    assert_eq!(
        serialized["mime_type"].as_str(),
        Some("application/octet-stream")
    );
    assert_eq!(serialized["byte_size"].as_u64(), Some(0));
}
