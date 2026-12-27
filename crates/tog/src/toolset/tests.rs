use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use schemars::{JsonSchema, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    InvalidToolset, InvalidToolsetVersion, StaticToolset, Toolset, ToolsetDefinition,
    ToolsetVersion,
};
use crate::tool::{FailureCategory, OperationFailure, Tool, ToolDefinition, ToolName};

#[derive(Deserialize, JsonSchema, Serialize)]
struct EchoParameters {
    message: String,
}

struct EchoTool {
    definition: ToolDefinition,
}

impl EchoTool {
    fn new() -> Self {
        Self {
            definition: tool_definition(
                "echo",
                "Echo a message.".to_owned(),
                json_schema!({ "type": "object" }),
            ),
        }
    }
}

impl Tool for EchoTool {
    fn definition(&self) -> &ToolDefinition {
        &self.definition
    }

    fn execute<'execute>(
        &'execute self,
        arguments: Value,
    ) -> BoxFuture<'execute, Result<Value, OperationFailure>> {
        async move {
            let parameters: EchoParameters =
                serde_json::from_value(arguments).map_err(|error| {
                    OperationFailure::try_new(
                        FailureCategory::InvalidArguments,
                        error.to_string(),
                        None,
                    )
                    .expect("the invalid-argument message should be valid")
                })?;
            Ok(json!({ "echo": parameters.message }))
        }
        .boxed()
    }
}

struct GreetingTool {
    definition: ToolDefinition,
}

impl GreetingTool {
    fn new() -> Self {
        Self {
            definition: tool_definition(
                "greet",
                "Greet a name.".to_owned(),
                json_schema!({ "type": "object" }),
            ),
        }
    }
}

impl Tool for GreetingTool {
    fn definition(&self) -> &ToolDefinition {
        &self.definition
    }

    fn execute<'execute>(
        &'execute self,
        arguments: Value,
    ) -> BoxFuture<'execute, Result<Value, OperationFailure>> {
        async move { Ok(json!({ "greeting": arguments, "seen": true })) }.boxed()
    }
}

fn tool_definition(
    name: &str,
    description: String,
    parameters: schemars::Schema,
) -> ToolDefinition {
    ToolDefinition::try_new(
        ToolName::try_new(name.to_owned()).expect("the tool name should be valid"),
        Some(description),
        parameters,
        Some(json_schema!({ "type": "object" })),
    )
    .expect("the tool definition should be valid")
}

fn named_tool(name: &str) -> Box<dyn Tool> {
    match name {
        "echo" => Box::new(EchoTool::new()),
        "greet" => Box::new(GreetingTool::new()),
        _ => panic!("unexpected tool name"),
    }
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
fn a_toolset_definition_round_trips_its_version_and_definitions() {
    let definition = ToolsetDefinition::try_new(vec![tool_definition(
        "echo",
        "Echo a message.".to_owned(),
        json_schema!({ "type": "object" }),
    )])
    .expect("the toolset definition should be valid");

    let restored: ToolsetDefinition = serde_json::from_value(
        serde_json::to_value(&definition).expect("the definition should serialize"),
    )
    .expect("the definition should deserialize");
    assert_eq!(restored, definition);
    assert_eq!(restored.version(), definition.version());
    assert_eq!(restored.tools().len(), 1);
    assert_eq!(restored.tools()[0].name().as_str(), "echo");
}

#[test]
fn an_empty_toolset_definition_can_be_constructed_without_tools() {
    let definition = ToolsetDefinition::try_new(Vec::new())
        .expect("an empty toolset definition should be valid");
    assert!(definition.tools().is_empty());
    assert_eq!(
        definition.describe(),
        format!("v{}: ", definition.version())
    );
    let restored: ToolsetDefinition = serde_json::from_value(
        serde_json::to_value(&definition).expect("the definition should serialize"),
    )
    .expect("the definition should deserialize");
    assert_eq!(restored, definition);
}

#[test]
fn a_toolset_definition_rejects_duplicate_names_on_construction() {
    assert!(matches!(
        ToolsetDefinition::try_new(vec![
            tool_definition("echo", "Echo a message.".to_owned(), json_schema!({ "type": "object" })),
            tool_definition("echo", "Echo again.".to_owned(), json_schema!({ "type": "object" })),
        ]),
        Err(InvalidToolset::DuplicateToolName { name }) if name.as_str() == "echo"
    ));
}

#[test]
fn a_toolset_definition_rejects_duplicate_names_on_deserialization() {
    let error = serde_json::from_value::<ToolsetDefinition>(serde_json::json!({
        "version": "toolset_test",
        "tools": [
            {
                "name": "echo",
                "inputSchema": { "type": "object" }
            },
            {
                "name": "echo",
                "inputSchema": { "type": "object" }
            }
        ]
    }))
    .expect_err("a toolset definition with duplicate names should be rejected");
    assert!(
        error.to_string().contains("duplicate tool name"),
        "the rejection must identify the duplicate name, was: {error}"
    );
}

#[test]
fn a_toolset_definition_rejects_an_inconsistent_serialized_version() {
    let definition = ToolsetDefinition::try_new(vec![tool_definition(
        "echo",
        "Echo a message.".to_owned(),
        json_schema!({ "type": "object" }),
    )])
    .expect("the toolset definition should be valid");
    let mut serialized =
        serde_json::to_value(&definition).expect("the definition should serialize");
    serialized["version"] = serde_json::json!("wrong");

    let error = serde_json::from_value::<ToolsetDefinition>(serialized)
        .expect_err("a version that disagrees with the definitions should be rejected");
    assert!(
        error.to_string().contains("version"),
        "the rejection must identify the inconsistent version, was: {error}"
    );
}

#[test]
fn a_toolset_definition_rejects_an_invalid_tool_on_deserialization() {
    let error = serde_json::from_value::<ToolsetDefinition>(serde_json::json!({
        "version": "toolset_test",
        "tools": [{
            "name": "shell",
            "description": "   ",
            "inputSchema": { "type": "object" }
        }]
    }))
    .expect_err("a toolset definition with an invalid tool should be rejected");
    assert!(
        error
            .to_string()
            .contains("tool description must not be empty"),
        "the rejection must identify the invalid tool, was: {error}"
    );
}

#[test]
fn a_toolset_derives_a_stable_version_from_its_definitions() {
    let first = StaticToolset::try_new(vec![named_tool("echo"), named_tool("greet")])
        .expect("the toolset should be valid");
    let second = StaticToolset::try_new(vec![named_tool("greet"), named_tool("echo")])
        .expect("the toolset should be valid");

    assert_eq!(first.definition().version(), second.definition().version());
    assert!(
        first
            .definition()
            .version()
            .as_str()
            .starts_with("toolset_")
    );
}

#[test]
fn a_toolset_version_changes_when_a_definition_changes() {
    let original =
        StaticToolset::try_new(vec![named_tool("echo")]).expect("the toolset should be valid");
    let changed = StaticToolset::try_new(vec![Box::new(EchoTool {
        definition: tool_definition(
            "echo",
            "Echo a message loudly.".to_owned(),
            json_schema!({ "type": "object" }),
        ),
    })])
    .expect("the toolset should be valid");

    assert_ne!(
        original.definition().version(),
        changed.definition().version()
    );
}

#[test]
fn a_toolset_rejects_duplicate_names() {
    assert!(matches!(
        StaticToolset::try_new(vec![named_tool("echo"), named_tool("echo")]),
        Err(InvalidToolset::DuplicateToolName { name }) if name.as_str() == "echo"
    ));
}

#[test]
fn a_toolset_lists_and_looks_up_tools() {
    let toolset = StaticToolset::try_new(vec![named_tool("echo"), named_tool("greet")])
        .expect("the toolset should be valid");

    let names = toolset
        .definition()
        .tools()
        .iter()
        .map(|definition| definition.name().as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["echo", "greet"]);
    let echo = ToolName::try_new("echo".to_owned()).expect("the tool name should be valid");
    let unknown = ToolName::try_new("missing".to_owned()).expect("the tool name should be valid");
    assert_eq!(
        toolset
            .get(&echo)
            .map(|tool| tool.definition().name().as_str()),
        Some("echo")
    );
    assert!(toolset.get(&unknown).is_none());
}

#[test]
fn an_empty_toolset_is_valid_and_has_a_version() {
    let toolset = StaticToolset::try_new(Vec::new()).expect("an empty toolset should be valid");
    assert!(toolset.definition().tools().is_empty());
    assert_eq!(toolset.definition().tools().len(), 0);
    assert!(
        toolset
            .definition()
            .version()
            .as_str()
            .starts_with("toolset_")
    );
}

#[test]
fn a_toolset_exposes_its_definition() {
    let toolset =
        StaticToolset::try_new(vec![named_tool("echo")]).expect("the toolset should be valid");
    let definition = toolset.definition();

    assert_eq!(definition.version(), toolset.definition().version());
    assert_eq!(definition.tools().len(), 1);
    assert_eq!(definition.tools()[0].name().as_str(), "echo");
}

#[test]
fn a_static_toolset_implements_the_toolset_contract() {
    let toolset: Box<dyn Toolset> = Box::new(
        StaticToolset::try_new(vec![named_tool("echo")]).expect("the toolset should be valid"),
    );
    let echo = ToolName::try_new("echo".to_owned()).expect("the tool name should be valid");
    let unknown = ToolName::try_new("missing".to_owned()).expect("the tool name should be valid");
    assert_eq!(
        toolset
            .get(&echo)
            .map(|tool| tool.definition().name().as_str()),
        Some("echo")
    );
    assert!(toolset.get(&unknown).is_none());
    assert_eq!(toolset.definition().tools().len(), 1);
    assert_eq!(toolset.definition().tools()[0].name().as_str(), "echo");
}

#[test]
fn combining_toolsets_combines_their_tools() {
    let first =
        StaticToolset::try_new(vec![named_tool("echo")]).expect("the toolset should be valid");
    let second =
        StaticToolset::try_new(vec![named_tool("greet")]).expect("the toolset should be valid");

    let combined =
        StaticToolset::try_combine(vec![first, second]).expect("the combination should be valid");
    let names = combined
        .definition()
        .tools()
        .iter()
        .map(|definition| definition.name().as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["echo", "greet"]);
    assert_eq!(combined.definition().tools().len(), 2);
    assert_eq!(
        combined.definition().version(),
        StaticToolset::try_new(vec![named_tool("echo"), named_tool("greet")])
            .expect("the direct toolset should be valid")
            .definition()
            .version(),
        "composition grouping must not affect the version"
    );
}

#[test]
fn combining_toolsets_is_independent_of_order() {
    let first = StaticToolset::try_combine(vec![
        StaticToolset::try_new(vec![named_tool("echo")]).expect("the toolset should be valid"),
        StaticToolset::try_new(vec![named_tool("greet")]).expect("the toolset should be valid"),
    ])
    .expect("the combination should be valid");
    let second = StaticToolset::try_combine(vec![
        StaticToolset::try_new(vec![named_tool("greet")]).expect("the toolset should be valid"),
        StaticToolset::try_new(vec![named_tool("echo")]).expect("the toolset should be valid"),
    ])
    .expect("the combination should be valid");
    assert_eq!(first.definition().version(), second.definition().version());
}

#[test]
fn combining_toolsets_rejects_duplicate_names_across_members() {
    let first =
        StaticToolset::try_new(vec![named_tool("echo")]).expect("the toolset should be valid");
    let second =
        StaticToolset::try_new(vec![named_tool("echo")]).expect("the toolset should be valid");

    assert!(matches!(
        StaticToolset::try_combine(vec![first, second]),
        Err(InvalidToolset::DuplicateToolName { name }) if name.as_str() == "echo"
    ));
}

#[test]
fn combining_empty_toolsets_produces_an_empty_toolset() {
    let combined = StaticToolset::try_combine(vec![
        StaticToolset::try_new(Vec::new()).expect("an empty toolset should be valid"),
        StaticToolset::try_new(Vec::new()).expect("an empty toolset should be valid"),
    ])
    .expect("combining empty toolsets should be valid");
    assert!(combined.definition().tools().is_empty());
}
