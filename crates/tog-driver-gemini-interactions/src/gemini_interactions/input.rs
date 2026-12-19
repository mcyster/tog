use std::collections::HashMap;

use schemars::Schema;
use serde_json::{Value, json};

use super::{PROVIDER_PAYLOAD_VERSION, THOUGHT_EVENT_TYPE};
use tog::conversation::{
    ConversationEventId, ConversationEventPayload, ModelSource, ModelSpecificEvent, ToolDefinition,
    ToolRequest, UserContent,
};
use tog::conversation_event_store::ConversationEventRecord;

pub(super) fn interactions_input(
    events: &[ConversationEventRecord],
    current_source: &ModelSource,
) -> Value {
    let model_request_sources = model_request_sources(events);
    let tool_request_details = tool_request_details(events);
    let steps = events
        .iter()
        .filter_map(|conversation_event| {
            let event = conversation_event.event();
            match event.payload() {
                ConversationEventPayload::User(user) => {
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
                ConversationEventPayload::ModelSpecificEvent(specific_event) => {
                    replay_thought(specific_event, &model_request_sources, current_source)
                }
                ConversationEventPayload::AssistantResponse(response) => Some(json!({
                    "type": "model_output",
                    "content": [{ "type": "text", "text": response.content() }],
                })),
                ConversationEventPayload::ToolRequest(request) => {
                    let call_id =
                        provider_call_id(request).unwrap_or_else(|| event.id().to_string());
                    Some(json!({
                        "type": "function_call",
                        "name": request.tool_name().as_str(),
                        "id": call_id,
                        "arguments": request.arguments().clone(),
                    }))
                }
                ConversationEventPayload::ToolResponse(response) => {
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
                ConversationEventPayload::TurnStart(_)
                | ConversationEventPayload::TurnEnd(_)
                | ConversationEventPayload::ModelRequest(_)
                | ConversationEventPayload::ModelResponse(_)
                | ConversationEventPayload::Automation(_)
                | ConversationEventPayload::Context(_)
                | ConversationEventPayload::Tools(_) => None,
            }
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
        "description": definition.description(),
        "parameters": provider_schema(definition.parameters()),
    })
}

fn provider_schema(schema: &Schema) -> Value {
    let mut schema = schema.as_value().clone();
    if let Value::Object(schema_object) = &mut schema {
        schema_object.remove("$schema");
    }
    schema
}

fn model_request_sources(
    events: &[ConversationEventRecord],
) -> HashMap<ConversationEventId, ModelSource> {
    events
        .iter()
        .filter_map(
            |conversation_event| match conversation_event.event().payload() {
                ConversationEventPayload::ModelRequest(request) => {
                    Some((conversation_event.event().id(), request.source().clone()))
                }
                _ => None,
            },
        )
        .collect()
}

fn tool_request_details(
    events: &[ConversationEventRecord],
) -> HashMap<ConversationEventId, (String, String)> {
    events
        .iter()
        .filter_map(
            |conversation_event| match conversation_event.event().payload() {
                ConversationEventPayload::ToolRequest(request) => {
                    let name = request.tool_name().as_str().to_owned();
                    let call_id = provider_call_id(request)
                        .unwrap_or_else(|| conversation_event.event().id().to_string());
                    Some((conversation_event.event().id(), (name, call_id)))
                }
                _ => None,
            },
        )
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
