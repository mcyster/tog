use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use schemars::{JsonSchema, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    InvalidToolset, InvalidToolsetDefinition, InvalidToolsetVersion, Toolset, ToolsetDefinition,
    ToolsetVersion,
};
use crate::tool::{
    FailureCategory, InvalidToolDefinition, OperationFailure, Tool, ToolDefinition, ToolName,
};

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
    let definition = ToolsetDefinition::new(
        ToolsetVersion::try_new("toolset_test".to_owned()).expect("the version should be valid"),
        vec![tool_definition(
            "echo",
            "Echo a message.".to_owned(),
            json_schema!({ "type": "object" }),
        )],
    );

    let restored: ToolsetDefinition = serde_json::from_value(
        serde_json::to_value(&definition).expect("the definition should serialize"),
    )
    .expect("the definition should deserialize");
    assert_eq!(restored, definition);
    assert_eq!(
        restored.version(),
        &ToolsetVersion::try_new("toolset_test".to_owned()).expect("the version should be valid")
    );
    assert_eq!(restored.tools().len(), 1);
    assert_eq!(restored.tools()[0].name().as_str(), "echo");
}

#[test]
fn an_empty_toolset_definition_is_valid_and_round_trips() {
    let definition = ToolsetDefinition::new(
        ToolsetVersion::try_new("toolset_empty".to_owned()).expect("the version should be valid"),
        Vec::new(),
    );
    definition
        .ensure_valid()
        .expect("an empty toolset definition should be valid");
    assert!(definition.describe().starts_with("vtoolset_empty: "));
}

#[test]
fn a_toolset_definition_rejects_an_invalid_deserialized_tool() {
    let definition: ToolsetDefinition = serde_json::from_value(serde_json::json!({
        "version": "toolset_test",
        "tools": [{
            "name": "shell",
            "description": "   ",
            "inputSchema": { "type": "object" }
        }]
    }))
    .expect("the toolset definition should deserialize");

    assert_eq!(
        definition.ensure_valid(),
        Err(InvalidToolsetDefinition::Definition(
            InvalidToolDefinition::EmptyDescription
        ))
    );
}

#[test]
fn a_toolset_derives_a_stable_version_from_its_definitions() {
    let first = Toolset::try_new(vec![named_tool("echo"), named_tool("greet")], Vec::new())
        .expect("the toolset should be valid");
    let second = Toolset::try_new(vec![named_tool("greet"), named_tool("echo")], Vec::new())
        .expect("the toolset should be valid");

    assert_eq!(first.version(), second.version());
    assert!(first.version().as_str().starts_with("toolset_"));
}

#[test]
fn a_toolset_version_changes_when_a_definition_changes() {
    let original = Toolset::try_new(vec![named_tool("echo")], Vec::new())
        .expect("the toolset should be valid");
    let changed = Toolset::try_new(
        vec![Box::new(EchoTool {
            definition: tool_definition(
                "echo",
                "Echo a message loudly.".to_owned(),
                json_schema!({ "type": "object" }),
            ),
        })],
        Vec::new(),
    )
    .expect("the toolset should be valid");

    assert_ne!(original.version(), changed.version());
}

#[test]
fn a_toolset_version_changes_when_provenance_changes() {
    let without_provenance = Toolset::try_new(vec![named_tool("echo")], Vec::new())
        .expect("the toolset should be valid");
    let with_provenance =
        Toolset::try_new(vec![named_tool("echo")], vec!["commit-abc123".to_owned()])
            .expect("the toolset should be valid");

    assert_ne!(without_provenance.version(), with_provenance.version());
}

#[test]
fn a_toolset_version_ignores_provenance_order_and_duplicates() {
    let unordered = Toolset::try_new(
        vec![named_tool("echo")],
        vec!["second".to_owned(), "first".to_owned(), "first".to_owned()],
    )
    .expect("the toolset should be valid");
    let ordered = Toolset::try_new(
        vec![named_tool("echo")],
        vec!["first".to_owned(), "second".to_owned()],
    )
    .expect("the toolset should be valid");

    assert_eq!(unordered.version(), ordered.version());
}

#[test]
fn a_toolset_rejects_duplicate_names() {
    assert!(matches!(
        Toolset::try_new(vec![named_tool("echo"), named_tool("echo")], Vec::new()),
        Err(InvalidToolset::DuplicateToolName { name }) if name.as_str() == "echo"
    ));
}

#[test]
fn a_toolset_rejects_an_invalid_definition() {
    let invalid_definition: ToolDefinition = serde_json::from_value(serde_json::json!({
        "name": "echo",
        "description": "   ",
        "inputSchema": { "type": "object" }
    }))
    .expect("the invalid definition should deserialize");

    struct WrappedTool {
        definition: ToolDefinition,
    }

    impl Tool for WrappedTool {
        fn definition(&self) -> &ToolDefinition {
            &self.definition
        }

        fn execute<'execute>(
            &'execute self,
            _arguments: Value,
        ) -> BoxFuture<'execute, Result<Value, OperationFailure>> {
            async move { Ok(json!({})) }.boxed()
        }
    }

    assert!(matches!(
        Toolset::try_new(
            vec![Box::new(WrappedTool { definition: invalid_definition })],
            Vec::new(),
        ),
        Err(InvalidToolset::InvalidDefinition { name, reason })
            if name.as_str() == "echo" && reason == "tool description must not be empty"
    ));
}

#[test]
fn a_toolset_lists_and_looks_up_tools() {
    let toolset = Toolset::try_new(vec![named_tool("echo"), named_tool("greet")], Vec::new())
        .expect("the toolset should be valid");

    let names = toolset
        .tools()
        .map(|tool| tool.definition().name().as_str())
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
    let toolset =
        Toolset::try_new(Vec::new(), Vec::new()).expect("an empty toolset should be valid");
    assert_eq!(toolset.tools().count(), 0);
    assert_eq!(toolset.definition().tools().len(), 0);
    assert!(toolset.version().as_str().starts_with("toolset_"));
}

#[test]
fn a_toolset_exposes_its_definition() {
    let toolset = Toolset::try_new(vec![named_tool("echo")], Vec::new())
        .expect("the toolset should be valid");
    let definition = toolset.definition();

    assert_eq!(definition.version(), toolset.version());
    assert_eq!(definition.tools().len(), 1);
    assert_eq!(definition.tools()[0].name().as_str(), "echo");
}

#[test]
fn combining_toolsets_preserves_tools_and_provenance() {
    let first = Toolset::try_new(vec![named_tool("echo")], vec!["commit-abc123".to_owned()])
        .expect("the first toolset should be valid");
    let second = Toolset::try_new(vec![named_tool("greet")], vec!["commit-def456".to_owned()])
        .expect("the second toolset should be valid");

    let combined =
        Toolset::try_combine(vec![first, second]).expect("the combination should be valid");
    let names = combined
        .tools()
        .map(|tool| tool.definition().name().as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["echo", "greet"]);
    assert_eq!(combined.definition().tools().len(), 2);

    let without_provenance = Toolset::try_combine(vec![
        Toolset::try_new(vec![named_tool("echo")], Vec::new())
            .expect("the toolset should be valid"),
        Toolset::try_new(vec![named_tool("greet")], Vec::new())
            .expect("the toolset should be valid"),
    ])
    .expect("the combination without provenance should be valid");
    assert_ne!(
        combined.version(),
        without_provenance.version(),
        "preserved constituent provenance changes the combined version"
    );
}

#[test]
fn combining_toolsets_is_independent_of_order() {
    let echo = Toolset::try_new(vec![named_tool("echo")], vec!["commit-abc123".to_owned()])
        .expect("the toolset should be valid");
    let greet = Toolset::try_new(vec![named_tool("greet")], vec!["commit-def456".to_owned()])
        .expect("the toolset should be valid");

    let first = Toolset::try_combine(vec![echo, greet]).expect("the combination should be valid");
    let second = Toolset::try_combine(vec![
        Toolset::try_new(vec![named_tool("greet")], vec!["commit-def456".to_owned()])
            .expect("the toolset should be valid"),
        Toolset::try_new(vec![named_tool("echo")], vec!["commit-abc123".to_owned()])
            .expect("the toolset should be valid"),
    ])
    .expect("the combination should be valid");
    assert_eq!(first.version(), second.version());
}

#[test]
fn combining_toolsets_rejects_duplicate_names_across_members() {
    let first = Toolset::try_new(vec![named_tool("echo")], Vec::new())
        .expect("the toolset should be valid");
    let second = Toolset::try_new(vec![named_tool("echo")], Vec::new())
        .expect("the toolset should be valid");

    assert!(matches!(
        Toolset::try_combine(vec![first, second]),
        Err(InvalidToolset::DuplicateToolName { name }) if name.as_str() == "echo"
    ));
}

#[test]
fn combining_empty_toolsets_produces_an_empty_toolset() {
    let combined = Toolset::try_combine(vec![
        Toolset::try_new(Vec::new(), Vec::new()).expect("an empty toolset should be valid"),
        Toolset::try_new(Vec::new(), Vec::new()).expect("an empty toolset should be valid"),
    ])
    .expect("combining empty toolsets should be valid");
    assert_eq!(combined.tools().count(), 0);
}
