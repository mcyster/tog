use serde_json::Value;

use tog::conversation::Usage;

pub(super) fn parsed_usage(payload: &Value) -> Option<Usage> {
    let usage = payload
        .get("usage")
        .or_else(|| payload.pointer("/response/usage"))?;
    if !usage.is_object() {
        return None;
    }
    let token_count = |name: &str| usage.get(name).and_then(Value::as_u64);
    let cache_read_input_tokens = usage
        .pointer("/input_tokens_details/cached_tokens")
        .and_then(Value::as_u64);
    let cache_write_input_tokens = usage
        .pointer("/input_tokens_details/cache_write_tokens")
        .and_then(Value::as_u64);
    let reasoning_output_tokens = usage
        .pointer("/output_tokens_details/reasoning_tokens")
        .and_then(Value::as_u64);
    let cost_usd = usage.get("cost").and_then(Value::as_f64);
    Usage::try_new(
        token_count("input_tokens"),
        token_count("output_tokens"),
        token_count("total_tokens"),
        cache_read_input_tokens,
        cache_write_input_tokens,
        reasoning_output_tokens,
        cost_usd,
    )
    .ok()
}

#[cfg(test)]
mod tests;
