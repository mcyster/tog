use std::collections::HashMap;

use schemars::Schema;
use serde_json::{Value, json};

use super::{PROVIDER_PAYLOAD_VERSION, THOUGHT_EVENT_TYPE};
use tog_conversation::{
    ConversationEvent, ConversationEventId, ConversationEventPayload, InterpretedEvent,
    ModelSource, ModelSpecificEvent, ToolRequest, UserContent,
};
use tog_tool::ToolDefinition;

pub(super) fn interactions_input(
    interpreted: &[InterpretedEvent],
    model_request_sources: &HashMap<ConversationEventId, ModelSource>,
    current_source: &ModelSource,
) -> Value {
    let tool_request_details = tool_request_details(interpreted);
    let steps = interpreted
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
                    "type": "user_input",
                    "content": [{ "type": "text", "text": text }],
                }))
            }
            InterpretedEvent::ModelSpecific { event, .. } => {
                replay_thought(event, model_request_sources, current_source)
            }
            InterpretedEvent::Assistant { response, .. } => Some(json!({
                "type": "model_output",
                "content": [{ "type": "text", "text": response.content() }],
            })),
            InterpretedEvent::ToolRequest { id, request } => {
                let call_id = provider_call_id(request).unwrap_or_else(|| id.to_string());
                Some(json!({
                    "type": "function_call",
                    "name": request.tool_name().as_str(),
                    "id": call_id,
                    "arguments": request.arguments().clone(),
                }))
            }
            InterpretedEvent::ToolResponse { response, .. } => {
                let (name, call_id) = tool_request_details
                    .get(&response.tool_request_id())
                    .cloned()
                    .unwrap_or_else(|| (String::new(), response.tool_request_id().to_string()));
                Some(json!({
                    "type": "function_result",
                    "name": name,
                    "call_id": call_id,
                    "result": [{
                        "type": "text",
                        "text": serde_json::to_string(response.outcome())
                            .expect("the tool response outcome should serialize"),
                    }],
                }))
            }
            InterpretedEvent::Observation(observation) => Some(json!({
                "type": "user_input",
                "content": [{
                    "type": "text",
                    "text": format!(
                        "[Observation] [{}]: {}",
                        observation.source(),
                        observation.content()
                    ),
                }],
            })),
            InterpretedEvent::ObservationRemoved(source) => Some(json!({
                "type": "user_input",
                "content": [{
                    "type": "text",
                    "text": format!("[Observation removed] {source}"),
                }],
            })),
        })
        .collect::<Vec<_>>();
    Value::Array(steps)
}

fn replay_thought(
    specific_event: &ModelSpecificEvent,
    model_request_sources: &HashMap<ConversationEventId, ModelSource>,
    current_source: &ModelSource,
) -> Option<Value> {
    if specific_event.provider_event_type() != THOUGHT_EVENT_TYPE
        || specific_event.provider_payload_version() != PROVIDER_PAYLOAD_VERSION
    {
        return None;
    }
    let origin = model_request_sources.get(&specific_event.model_request_id())?;
    if origin != current_source {
        return None;
    }
    let payload = specific_event.payload();
    let signature = payload
        .get("signature")
        .and_then(Value::as_str)
        .filter(|signature| !signature.is_empty());
    let summary = payload
        .get("summary")
        .and_then(Value::as_array)
        .filter(|summary| summary.iter().all(is_text_content));
    if signature.is_none() && summary.is_none() {
        return None;
    }
    let mut step = json!({ "type": "thought" });
    if let Some(signature) = signature {
        step["signature"] = Value::String(signature.to_owned());
    }
    if let Some(summary) = summary {
        step["summary"] = Value::Array(summary.clone());
    }
    Some(step)
}

fn is_text_content(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str) == Some("text")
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

fn tool_request_details(
    interpreted: &[InterpretedEvent],
) -> HashMap<ConversationEventId, (String, String)> {
    interpreted
        .iter()
        .filter_map(|item| match item {
            InterpretedEvent::ToolRequest { id, request } => {
                let name = request.tool_name().as_str().to_owned();
                let call_id = provider_call_id(request).unwrap_or_else(|| id.to_string());
                Some((*id, (name, call_id)))
            }
            _ => None,
        })
        .collect()
}

fn provider_call_id(request: &ToolRequest) -> Option<String> {
    request
        .data()
        .and_then(|data| data.content().get("call_id"))
        .and_then(Value::as_str)
        .filter(|call_id| !call_id.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests;
