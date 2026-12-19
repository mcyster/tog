use serde_json::json;

use super::parsed_usage;

#[test]
fn parsed_usage_maps_each_reported_value_and_keeps_missing_values_unknown() {
    let usage = parsed_usage(&json!({
        "event_type": "interaction.completed",
        "interaction": {
            "status": "completed",
            "usage": {
                "total_input_tokens": 100,
                "total_output_tokens": 50,
                "total_thought_tokens": 20,
                "total_cached_tokens": 10,
                "total_tokens": 150
            }
        }
    }))
    .expect("the usage should parse");

    assert_eq!(usage.input_tokens(), Some(100));
    assert_eq!(usage.output_tokens(), Some(50));
    assert_eq!(usage.total_tokens(), Some(150));
    assert_eq!(usage.cache_read_input_tokens(), Some(10));
    assert_eq!(usage.reasoning_output_tokens(), Some(20));
}

#[test]
fn parsed_usage_drops_an_inconsistent_total_that_includes_internal_tokens() {
    let usage = parsed_usage(&json!({
        "event_type": "interaction.completed",
        "interaction": {
            "usage": {
                "total_input_tokens": 11,
                "total_output_tokens": 90,
                "total_thought_tokens": 245,
                "total_tokens": 346
            }
        }
    }))
    .expect("the usage should parse");

    assert_eq!(usage.input_tokens(), Some(11));
    assert_eq!(usage.output_tokens(), Some(90));
    assert_eq!(
        usage.total_tokens(),
        None,
        "a total that includes internal thought tokens must not become a misleading total"
    );
    assert_eq!(
        usage.reasoning_output_tokens(),
        None,
        "thought tokens that exceed output tokens must not become a misleading reasoning count"
    );
}

#[test]
fn parsed_usage_requires_at_least_one_reported_value() {
    assert!(parsed_usage(&json!({ "interaction": {} })).is_none());
}
