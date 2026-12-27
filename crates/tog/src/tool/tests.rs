use schemars::json_schema;
use serde_json::Value;

use super::{InvalidToolDefinition, ToolDefinition, ToolName};

fn mcp_minimal_tool_fixture() -> Value {
    serde_json::json!({
        "name": "get_current_time",
        "inputSchema": { "type": "object", "additionalProperties": false }
    })
}

fn mcp_complete_tool_fixture() -> Value {
    serde_json::json!({
        "name": "get_weather_data",
        "title": "Weather Data Retriever",
        "description": "Get current weather data for a location",
        "inputSchema": {
            "type": "object",
            "properties": {
                "location": {
                    "type": "string",
                    "description": "City name or zip code"
                }
            },
            "required": ["location"]
        },
        "outputSchema": {
            "type": "object",
            "properties": {
                "temperature": {
                    "type": "number",
                    "description": "Temperature in celsius"
                },
                "conditions": {
                    "type": "string",
                    "description": "Weather conditions description"
                },
                "humidity": {
                    "type": "number",
                    "description": "Humidity percentage"
                }
            },
            "required": ["temperature", "conditions", "humidity"]
        }
    })
}

fn mcp_extended_tool_fixture() -> Value {
    serde_json::json!({
        "name": "shell_execute",
        "title": "Shell Runner",
        "inputSchema": {
            "type": "object",
            "properties": { "commands": { "type": "string" } },
            "required": ["commands"]
        },
        "outputSchema": { "type": "array", "items": { "type": "string" } },
        "_meta": { "io.tog/extension": "kept" },
        "x-future-field": { "nested": true }
    })
}

#[test]
fn tool_names_reject_blank_values() {
    assert_eq!(
        ToolName::try_new("   ".to_owned()),
        Err(InvalidToolDefinition::EmptyToolName)
    );
    assert!(serde_json::from_str::<ToolName>("\"  \"").is_err());
}

#[test]
fn tool_definitions_reject_a_blank_description() {
    assert_eq!(
        ToolDefinition::try_new(
            ToolName::try_new("shell".to_owned()).expect("the tool name should be valid"),
            Some("  ".to_owned()),
            json_schema!({ "type": "object" }),
            Some(json_schema!({ "type": "object" })),
        ),
        Err(InvalidToolDefinition::EmptyDescription)
    );
}

#[test]
fn tool_definitions_reject_a_missing_name() {
    let error = serde_json::from_value::<ToolDefinition>(serde_json::json!({
        "inputSchema": { "type": "object" }
    }))
    .expect_err("a tool definition without a name should be rejected");
    assert!(
        error.to_string().contains("name"),
        "the rejection must identify the required name attribute, was: {error}"
    );
}

#[test]
fn tool_definitions_reject_a_blank_name() {
    let error = serde_json::from_value::<ToolDefinition>(serde_json::json!({
        "name": "  ",
        "inputSchema": { "type": "object" }
    }))
    .expect_err("a tool definition with a blank name should be rejected");
    assert!(
        error.to_string().contains("tool name must not be empty"),
        "the rejection must identify the blank name, was: {error}"
    );
}

#[test]
fn tool_definitions_reject_a_malformed_name() {
    serde_json::from_value::<ToolDefinition>(serde_json::json!({
        "name": 42,
        "inputSchema": { "type": "object" }
    }))
    .expect_err("a tool definition with a non-string name should be rejected");
}

#[test]
fn a_minimal_mcp_tool_definition_deserializes() {
    let fixture = mcp_minimal_tool_fixture();
    let definition: ToolDefinition =
        serde_json::from_value(fixture.clone()).expect("a minimal MCP tool should deserialize");

    assert_eq!(definition.name().as_str(), "get_current_time");
    assert_eq!(definition.description(), None);
    assert_eq!(definition.output_schema(), None);
    assert_eq!(
        definition.input_schema().as_value()["type"],
        serde_json::json!("object")
    );
    assert_eq!(
        serde_json::from_value::<ToolDefinition>(
            serde_json::to_value(&definition).expect("the minimal definition should serialize")
        )
        .expect("the minimal definition should round trip"),
        definition
    );
    assert_eq!(
        serde_json::to_value(&definition).expect("the minimal definition should serialize"),
        fixture
    );
}

#[test]
fn a_complete_mcp_tool_definition_survives_a_json_round_trip() {
    let fixture = mcp_complete_tool_fixture();

    let definition: ToolDefinition =
        serde_json::from_value(fixture.clone()).expect("the complete MCP tool should deserialize");
    let restored: Value =
        serde_json::to_value(&definition).expect("the complete MCP tool should serialize");
    assert_eq!(restored, fixture);
    assert_eq!(
        definition.extra()["title"],
        serde_json::json!("Weather Data Retriever")
    );
    assert_eq!(
        definition
            .output_schema()
            .expect("the output schema should be present")
            .as_value()["type"],
        serde_json::json!("object")
    );
}

#[test]
fn a_native_tool_definition_serializes_to_mcp_conforming_json() {
    let definition = ToolDefinition::try_new(
        ToolName::try_new("shell_execute".to_owned()).expect("the tool name should be valid"),
        Some("Run a command.".to_owned()),
        json_schema!({
            "type": "object",
            "properties": { "commands": { "type": "string" } },
            "required": ["commands"]
        }),
        Some(json_schema!({
            "type": "object",
            "properties": { "completed": { "type": "boolean" } }
        })),
    )
    .expect("the native definition should be valid");

    let value = serde_json::to_value(&definition).expect("the native definition should serialize");
    assert_eq!(
        value,
        serde_json::json!({
            "name": "shell_execute",
            "description": "Run a command.",
            "inputSchema": {
                "type": "object",
                "properties": { "commands": { "type": "string" } },
                "required": ["commands"]
            },
            "outputSchema": {
                "type": "object",
                "properties": { "completed": { "type": "boolean" } }
            }
        })
    );
    assert!(value.get("parameters").is_none());
    assert!(value.get("result").is_none());
}

#[test]
fn mcp_optional_attributes_and_unknown_metadata_survive_round_trips() {
    let fixture = mcp_extended_tool_fixture();

    let definition: ToolDefinition =
        serde_json::from_value(fixture.clone()).expect("the extended MCP tool should deserialize");
    let value = serde_json::to_value(&definition).expect("the extended tool should serialize");
    assert_eq!(value, fixture);
    assert_eq!(
        definition
            .meta()
            .expect("the meta object should be present")["io.tog/extension"],
        serde_json::json!("kept")
    );
    assert_eq!(
        definition.extra()["x-future-field"],
        serde_json::json!({ "nested": true })
    );
}

#[test]
fn mcp_input_schema_roots_other_than_object_are_rejected() {
    for root in [
        serde_json::json!({ "type": "string" }),
        serde_json::json!({ "type": "array" }),
        serde_json::json!({ "type": ["string"] }),
        serde_json::json!({ "properties": { "commands": { "type": "string" } } }),
    ] {
        let name =
            ToolName::try_new("bad_input".to_owned()).expect("the tool name should be valid");
        let input_schema: schemars::Schema =
            serde_json::from_value(root).expect("the root should deserialize as a schema");
        assert_eq!(
            ToolDefinition::try_new(
                name,
                None,
                input_schema,
                Some(json_schema!({ "type": "object" })),
            ),
            Err(InvalidToolDefinition::InputSchemaNotObject)
        );
    }

    let deserialization_error = serde_json::from_value::<ToolDefinition>(serde_json::json!({
        "name": "bad_input",
        "inputSchema": { "type": "string" }
    }))
    .expect_err("a non-object input schema root should be rejected on deserialization");
    assert!(
        deserialization_error
            .to_string()
            .contains("tool input schema must describe a JSON object"),
        "the rejection must identify the invalid input schema, was: {deserialization_error}"
    );
}

#[test]
fn mcp_output_schema_roots_accept_any_json_value() {
    let name =
        || ToolName::try_new("any_output".to_owned()).expect("the tool name should be valid");
    for root in [
        serde_json::json!({ "type": "array", "items": { "type": "string" } }),
        serde_json::json!({ "type": "string" }),
        serde_json::json!({ "type": "number" }),
        serde_json::json!({ "type": "object", "properties": {} }),
        serde_json::json!({}),
    ] {
        let output_schema: schemars::Schema =
            serde_json::from_value(root).expect("the root should deserialize as a schema");
        let definition = ToolDefinition::try_new(
            name(),
            None,
            json_schema!({ "type": "object" }),
            Some(output_schema),
        )
        .expect("any output schema root should be accepted");
        assert!(definition.output_schema().is_some());
    }
    ToolDefinition::try_new(name(), None, json_schema!({ "type": "object" }), None)
        .expect("an omitted output schema should be accepted");
}
