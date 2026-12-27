use schemars::json_schema;
use serde_json::Value;

use super::{
    InvalidToolDefinition, InvalidToolsetVersion, Tool, ToolAvailability, ToolDefinition, ToolName,
    Tools, ToolsetVersion,
};

fn tool_definition(name: &str) -> ToolDefinition {
    ToolDefinition::try_new(
        ToolName::try_new(name.to_owned()).expect("the tool name should be valid"),
        Some("Run a command.".to_owned()),
        json_schema!({ "type": "object" }),
        Some(json_schema!({ "type": "object" })),
    )
    .expect("the tool definition should be valid")
}

fn toolset_version() -> ToolsetVersion {
    ToolsetVersion::try_new("toolset_test".to_owned()).expect("the version should be valid")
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
fn toolset_versions_reject_blank_values() {
    assert_eq!(
        ToolsetVersion::try_new("  ".to_owned()),
        Err(InvalidToolsetVersion::EmptyVersion)
    );
    assert!(serde_json::from_str::<ToolsetVersion>("\" \"").is_err());
}

#[test]
fn toolset_versions_preserve_the_supplied_value() {
    let version = ToolsetVersion::try_new(" v1 ".to_owned()).expect("the version should be valid");
    assert_eq!(version.as_str(), " v1 ");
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
fn tools_round_trip_their_version_definitions_and_availability() {
    let tools = Tools::new(
        toolset_version(),
        vec![
            Tool::new(tool_definition("shell"), ToolAvailability::Immediate),
            Tool::new(tool_definition("search"), ToolAvailability::Discoverable),
        ],
    );

    let restored: Tools =
        serde_json::from_value(serde_json::to_value(&tools).expect("the tools should serialize"))
            .expect("the tools should deserialize");
    assert_eq!(restored, tools);
    assert_eq!(restored.version(), &toolset_version());
    assert_eq!(restored.tools().len(), 2);
    assert_eq!(
        restored.tools()[0].availability(),
        ToolAvailability::Immediate
    );
    assert_eq!(
        restored.tools()[1].availability(),
        ToolAvailability::Discoverable
    );
    assert_eq!(restored.tools()[0].definition().name().as_str(), "shell");
    assert!(
        restored.tools()[1]
            .definition()
            .input_schema()
            .as_value()
            .is_object()
    );
}

#[test]
fn availability_serializes_its_policy_names() {
    assert_eq!(
        serde_json::to_value(ToolAvailability::Immediate).expect("the value should serialize"),
        serde_json::json!("immediate")
    );
    assert_eq!(
        serde_json::to_value(ToolAvailability::Discoverable).expect("the value should serialize"),
        serde_json::json!("discoverable")
    );
}

#[test]
fn empty_tools_are_valid_and_clear_available_tools() {
    let tools = Tools::new(toolset_version(), Vec::new());
    assert!(tools.tools().is_empty());
    tools
        .ensure_valid()
        .expect("an empty tools declaration should be valid");
}

#[test]
fn tools_reject_a_blank_deserialized_version() {
    let tools: Result<Tools, _> = serde_json::from_value(serde_json::json!({
        "version": "   ",
        "tools": []
    }));
    assert!(tools.is_err());
}

#[test]
fn tools_reject_an_invalid_deserialized_definition() {
    let tools: Tools = serde_json::from_value(serde_json::json!({
        "version": "toolset_test",
        "tools": [{
            "definition": {
                "name": "shell",
                "description": "   ",
                "inputSchema": { "type": "object" },
                "outputSchema": { "type": "object" }
            },
            "availability": "immediate"
        }]
    }))
    .expect("the tools should deserialize");

    assert_eq!(
        tools.ensure_valid(),
        Err(super::InvalidTools::Definition(
            InvalidToolDefinition::EmptyDescription
        ))
    );
}

#[test]
fn a_minimal_mcp_tool_definition_deserializes() {
    let definition: ToolDefinition = serde_json::from_value(serde_json::json!({
        "name": "get_current_time",
        "inputSchema": { "type": "object", "additionalProperties": false }
    }))
    .expect("a minimal MCP tool should deserialize");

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
}

#[test]
fn a_complete_mcp_tool_definition_survives_a_json_round_trip() {
    let fixture = serde_json::json!({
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
    });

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
fn a_native_tool_definition_serializes_to_the_expected_mcp_json() {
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
fn optional_attributes_and_unknown_metadata_survive_round_trips() {
    let fixture = serde_json::json!({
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
    });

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
fn input_schemas_with_non_object_roots_are_rejected() {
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

    let deserialized: ToolDefinition = serde_json::from_value(serde_json::json!({
        "name": "bad_input",
        "inputSchema": { "type": "string" }
    }))
    .expect("an input schema root with a non-object type should deserialize");
    assert_eq!(
        deserialized.ensure_valid(),
        Err(InvalidToolDefinition::InputSchemaNotObject)
    );
}

#[test]
fn output_schemas_accept_any_json_value_root() {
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
