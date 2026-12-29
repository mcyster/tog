use std::collections::HashMap;

use schemars::Schema;
use serde_json::{Value, json};

use super::{PROVIDER_PAYLOAD_VERSION, REASONING_ITEM_EVENT_TYPE};
use tog_conversation::{
    ConversationEvent, ConversationEventId, ConversationEventPayload, InterpretedEvent,
    ModelSource, ModelSpecificEvent, ToolRequest, UserContent,
};
use tog_tool::ToolDefinition;

pub(super) fn responses_input(
    interpreted: &[InterpretedEvent],
    model_request_sources: &HashMap<ConversationEventId, ModelSource>,
    current_source: &ModelSource,
) -> Value {
    let provider_call_ids = provider_tool_call_ids(interpreted);
    let input = interpreted
        .iter()
        .filter_map(|item| match item {
            InterpretedEvent::User { user, .. } => {
                let text = user
                    .content()
                    .iter()
                    .map(|content| match content {
                        UserContent::Text(text) => text.as_str(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Some(json!({
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": text }],
                }))
            }
            InterpretedEvent::ModelSpecific { event, .. } => {
                replay_reasoning_item(event, model_request_sources, current_source)
            }
            InterpretedEvent::Assistant { id, response } => Some(json!({
                "type": "message",
                "role": "assistant",
                "id": id.to_string(),
                "status": "completed",
                "content": [{
                    "type": "output_text",
                    "text": response.content(),
                    "annotations": [],
                }],
            })),
            InterpretedEvent::ToolRequest { id, request } => {
                let call_id = provider_call_ids
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| id.to_string());
                Some(json!({
                    "type": "function_call",
                    "id": id.to_string(),
                    "call_id": call_id,
                    "name": request.tool_name().as_str(),
                    "arguments": serde_json::to_string(request.arguments())
                        .expect("the tool request arguments should serialize"),
                }))
            }
            InterpretedEvent::ToolResponse { id, response } => {
                let call_id = provider_call_ids
                    .get(&response.tool_request_id())
                    .cloned()
                    .unwrap_or_else(|| response.tool_request_id().to_string());
                Some(json!({
                    "type": "function_call_output",
                    "id": id.to_string(),
                    "call_id": call_id,
                    "output": serde_json::to_string(response.outcome())
                        .expect("the tool response outcome should serialize"),
                }))
            }
            InterpretedEvent::Observation(observation) => Some(json!({
                "type": "message",
                "role": "user",
                "content": [{
                    "type": "input_text",
                    "text": format!(
                        "[Observation] [{}]: {}",
                        observation.source(),
                        observation.content()
                    ),
                }],
            })),
            InterpretedEvent::ObservationRemoved(source) => Some(json!({
                "type": "message",
                "role": "user",
                "content": [{
                    "type": "input_text",
                    "text": format!("[Observation removed] {source}"),
                }],
            })),
        })
        .collect::<Vec<_>>();
    Value::Array(input)
}

fn replay_reasoning_item(
    specific_event: &ModelSpecificEvent,
    model_request_sources: &HashMap<ConversationEventId, ModelSource>,
    current_source: &ModelSource,
) -> Option<Value> {
    if specific_event.provider_event_type() != REASONING_ITEM_EVENT_TYPE
        || specific_event.provider_payload_version() != PROVIDER_PAYLOAD_VERSION
    {
        return None;
    }
    let origin = model_request_sources.get(&specific_event.model_request_id())?;
    if origin != current_source {
        return None;
    }
    let payload = specific_event.payload();
    let item_id = payload.get("item_id").and_then(Value::as_str)?;
    let summary = payload.get("summary").and_then(Value::as_array)?;
    if !summary.iter().all(is_summary_text) {
        return None;
    }
    let mut item = json!({ "type": "reasoning", "id": item_id });
    item["summary"] = Value::Array(summary.clone());
    if let Some(encrypted_content) = payload.get("encrypted_content").and_then(Value::as_str) {
        item["encrypted_content"] = Value::String(encrypted_content.to_owned());
    }
    Some(item)
}

pub(super) fn model_request_sources(
    events: &[ConversationEvent],
) -> HashMap<ConversationEventId, ModelSource> {
    events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::ModelRequest(request) => {
                Some((event.id(), request.source().clone()))
            }
            _ => None,
        })
        .collect()
}

pub(super) fn is_summary_text(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str) == Some("summary_text")
        && value.get("text").and_then(Value::as_str).is_some()
}

pub(super) fn provider_tool(definition: &ToolDefinition) -> Value {
    json!({
        "type": "function",
        "name": definition.name().as_str(),
        "description": definition.description().unwrap_or_default(),
        "parameters": provider_schema(definition.input_schema()),
    })
}

fn provider_schema(schema: &Schema) -> Value {
    let mut schema = schema.as_value().clone();
    if let Value::Object(schema_object) = &mut schema {
        schema_object.remove("$schema");
    }
    schema
}

fn provider_tool_call_ids(
    interpreted: &[InterpretedEvent],
) -> HashMap<ConversationEventId, String> {
    interpreted
        .iter()
        .filter_map(|item| match item {
            InterpretedEvent::ToolRequest { id, request } => {
                provider_tool_call_id(request).map(|call_id| (*id, call_id))
            }
            _ => None,
        })
        .collect()
}

fn provider_tool_call_id(request: &ToolRequest) -> Option<String> {
    request
        .data()
        .and_then(|data| data.content().get("call_id"))
        .and_then(Value::as_str)
        .filter(|call_id| !call_id.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests;
