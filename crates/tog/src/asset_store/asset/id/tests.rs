use std::str::FromStr;

use super::{AssetId, InvalidAssetId};

#[test]
fn asset_identifier_round_trips_through_its_display_and_storage_forms() {
    let asset_id = AssetId::new();

    assert_eq!(asset_id.to_string(), asset_id.storage_key());
    let reparsed = AssetId::from_str(&asset_id.storage_key())
        .expect("the displayed asset identifier should parse back");
    assert_eq!(reparsed, asset_id);
}

#[test]
fn asset_identifier_accepts_an_unprefixed_uuid() {
    let uuid_text = uuid::Uuid::now_v7().simple().to_string();

    let reparsed = AssetId::from_str(&uuid_text)
        .expect("an unprefixed uuid should parse as an asset identifier");

    assert_eq!(reparsed.to_string(), format!("ast_{uuid_text}"));
}

#[test]
fn asset_identifier_rejects_unknown_text() {
    let error = AssetId::from_str("not-an-asset").expect_err("the text should be rejected");

    assert!(matches!(error, InvalidAssetId { .. }));
}

#[test]
fn asset_identifier_serializes_to_its_display_representation_and_round_trips() {
    let asset_id = AssetId::new();

    let serialized = serde_json::to_value(asset_id).expect("the asset identifier should serialize");
    assert_eq!(
        serialized,
        serde_json::Value::String(asset_id.storage_key())
    );
    let deserialized: AssetId =
        serde_json::from_value(serialized).expect("the asset identifier should parse");
    assert_eq!(deserialized, asset_id);
}
