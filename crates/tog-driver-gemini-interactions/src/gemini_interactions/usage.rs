use serde_json::Value;

use tog::conversation::Usage;

pub(super) fn parsed_usage(payload: &Value) -> Option<Usage> {
    let usage = payload
        .pointer("/interaction/usage")
        .or_else(|| payload.get("usage"))?;
    if !usage.is_object() {
        return None;
    }
    let input_tokens = usage.get("total_input_tokens").and_then(Value::as_u64);
    let output_tokens = usage.get("total_output_tokens").and_then(Value::as_u64);
    let reported_total_tokens = usage.get("total_tokens").and_then(Value::as_u64);
    let reported_cache_read_tokens = usage.get("total_cached_tokens").and_then(Value::as_u64);
    let reported_reasoning_tokens = usage.get("total_thought_tokens").and_then(Value::as_u64);
    Usage::try_new(
        input_tokens,
        output_tokens,
        consistent_total(input_tokens, output_tokens, reported_total_tokens),
        within_input(input_tokens, reported_cache_read_tokens),
        None,
        within_output(output_tokens, reported_reasoning_tokens),
        None,
    )
    .ok()
}

fn consistent_total(
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
) -> Option<u64> {
    match (input_tokens, output_tokens, total_tokens) {
        (Some(input_tokens), Some(output_tokens), Some(total_tokens))
            if input_tokens.checked_add(output_tokens) == Some(total_tokens) =>
        {
            Some(total_tokens)
        }
        _ => None,
    }
}

fn within_input(input_tokens: Option<u64>, tokens: Option<u64>) -> Option<u64> {
    match (input_tokens, tokens) {
        (Some(input_tokens), Some(tokens)) if tokens > input_tokens => None,
        (_, tokens) => tokens,
    }
}

fn within_output(output_tokens: Option<u64>, tokens: Option<u64>) -> Option<u64> {
    match (output_tokens, tokens) {
        (Some(output_tokens), Some(tokens)) if tokens > output_tokens => None,
        (_, tokens) => tokens,
    }
}

#[cfg(test)]
mod tests;
