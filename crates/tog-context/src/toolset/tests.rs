use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use schemars::{JsonSchema, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{CompositeToolProvider, DiscoveryError, Tool, ToolDefinition, ToolProvider, Toolset};
use tog::conversation::{FailureCategory, OperationFailure, ToolName};

#[derive(Deserialize, JsonSchema, Serialize)]
struct EchoParameters {
    message: String,
}

struct EchoTool {
    definition: tog::conversation::ToolDefinition,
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

impl ToolDefinition for EchoTool {
    fn name(&self) -> &ToolName {
        self.definition.name()
    }

    fn description(&self) -> &str {
        self.definition.description()
    }

    fn parameters(&self) -> &schemars::Schema {
        self.definition.parameters()
    }

    fn result(&self) -> &schemars::Schema {
        self.definition.result()
    }
}

impl Tool for EchoTool {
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
    definition: tog::conversation::ToolDefinition,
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

impl ToolDefinition for GreetingTool {
    fn name(&self) -> &ToolName {
        self.definition.name()
    }

    fn description(&self) -> &str {
        self.definition.description()
    }

    fn parameters(&self) -> &schemars::Schema {
        self.definition.parameters()
    }

    fn result(&self) -> &schemars::Schema {
        self.definition.result()
    }
}

impl Tool for GreetingTool {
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
) -> tog::conversation::ToolDefinition {
    tog::conversation::ToolDefinition::try_new(
        ToolName::try_new(name.to_owned()).expect("the tool name should be valid"),
        description,
        parameters,
        json_schema!({ "type": "object" }),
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

fn echo_provider(provenance: Vec<String>) -> Box<dyn ToolProvider> {
    struct SingleToolProvider {
        provenance: Vec<String>,
    }

    impl ToolProvider for SingleToolProvider {
        fn tools<'discovery>(
            &'discovery self,
        ) -> BoxFuture<'discovery, Result<Toolset, DiscoveryError>> {
            async move { Toolset::try_new(vec![named_tool("echo")], self.provenance.clone()) }
                .boxed()
        }
    }

    Box::new(SingleToolProvider { provenance })
}

fn greeting_provider(provenance: Vec<String>) -> Box<dyn ToolProvider> {
    struct SingleToolProvider {
        provenance: Vec<String>,
    }

    impl ToolProvider for SingleToolProvider {
        fn tools<'discovery>(
            &'discovery self,
        ) -> BoxFuture<'discovery, Result<Toolset, DiscoveryError>> {
            async move { Toolset::try_new(vec![named_tool("greet")], self.provenance.clone()) }
                .boxed()
        }
    }

    Box::new(SingleToolProvider { provenance })
}

fn duplicate_name_provider() -> Box<dyn ToolProvider> {
    struct DuplicateNameProvider;

    impl ToolProvider for DuplicateNameProvider {
        fn tools<'discovery>(
            &'discovery self,
        ) -> BoxFuture<'discovery, Result<Toolset, DiscoveryError>> {
            async move {
                Toolset::try_new(vec![named_tool("echo"), named_tool("echo")], Vec::new())
            }
            .boxed()
        }
    }

    Box::new(DuplicateNameProvider)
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
        Err(DiscoveryError::DuplicateToolName { name }) if name.as_str() == "echo"
    ));
}

#[test]
fn a_toolset_rejects_an_invalid_definition() {
    struct BlankDescriptionTool {
        name: ToolName,
        parameters: schemars::Schema,
        result: schemars::Schema,
    }

    impl BlankDescriptionTool {
        fn new() -> Self {
            Self {
                name: ToolName::try_new("echo".to_owned()).expect("the tool name should be valid"),
                parameters: json_schema!({ "type": "object" }),
                result: json_schema!({ "type": "object" }),
            }
        }
    }

    impl ToolDefinition for BlankDescriptionTool {
        fn name(&self) -> &ToolName {
            &self.name
        }

        fn description(&self) -> &str {
            "  "
        }

        fn parameters(&self) -> &schemars::Schema {
            &self.parameters
        }

        fn result(&self) -> &schemars::Schema {
            &self.result
        }
    }

    impl Tool for BlankDescriptionTool {
        fn execute<'execute>(
            &'execute self,
            _arguments: Value,
        ) -> BoxFuture<'execute, Result<Value, OperationFailure>> {
            async move { Ok(json!({})) }.boxed()
        }
    }

    assert!(matches!(
        Toolset::try_new(vec![Box::new(BlankDescriptionTool::new())], Vec::new()),
        Err(DiscoveryError::InvalidDefinition { name, reason })
            if name.as_str() == "echo" && reason == "tool description must not be empty"
    ));
}

#[test]
fn a_toolset_lists_and_looks_up_tools() {
    let toolset = Toolset::try_new(vec![named_tool("echo"), named_tool("greet")], Vec::new())
        .expect("the toolset should be valid");

    let names = toolset
        .tools()
        .map(|tool| tool.name().as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["echo", "greet"]);
    let echo = ToolName::try_new("echo".to_owned()).expect("the tool name should be valid");
    let unknown = ToolName::try_new("missing".to_owned()).expect("the tool name should be valid");
    assert_eq!(
        toolset.get(&echo).map(|tool| tool.name().as_str()),
        Some("echo")
    );
    assert!(toolset.get(&unknown).is_none());
}

#[test]
fn an_empty_toolset_is_valid_and_has_a_version() {
    let toolset =
        Toolset::try_new(Vec::new(), Vec::new()).expect("an empty toolset should be valid");
    assert_eq!(toolset.tools().count(), 0);
    assert!(toolset.version().as_str().starts_with("toolset_"));
}

#[test]
fn a_toolset_declares_immediate_conversation_tools_with_its_version() {
    let toolset = Toolset::try_new(vec![named_tool("echo")], Vec::new())
        .expect("the toolset should be valid");
    let declaration = toolset.declaration();

    assert_eq!(declaration.version().as_str(), toolset.version().as_str());
    assert_eq!(declaration.tools().len(), 1);
    assert_eq!(declaration.tools()[0].definition().name().as_str(), "echo");
    assert!(
        declaration.tools()[0].availability() == tog::conversation::ToolAvailability::Immediate
    );
}

#[tokio::test]
async fn a_composite_provider_combines_toolsets_from_different_providers() {
    let composite = CompositeToolProvider::new(vec![
        echo_provider(Vec::new()),
        greeting_provider(Vec::new()),
    ]);
    let toolset = composite
        .tools()
        .await
        .expect("the composite discovery should succeed");

    let names = toolset
        .tools()
        .map(|tool| tool.name().as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["echo", "greet"]);
}

#[tokio::test]
async fn a_composite_provider_version_is_independent_of_provider_order() {
    let first = CompositeToolProvider::new(vec![
        echo_provider(Vec::new()),
        greeting_provider(Vec::new()),
    ]);
    let second = CompositeToolProvider::new(vec![
        greeting_provider(Vec::new()),
        echo_provider(Vec::new()),
    ]);

    let first_toolset = first
        .tools()
        .await
        .expect("the first composite should succeed");
    let second_toolset = second
        .tools()
        .await
        .expect("the second composite should succeed");
    assert_eq!(first_toolset.version(), second_toolset.version());
}

#[tokio::test]
async fn a_composite_provider_preserves_constituent_provenance() {
    let composite = CompositeToolProvider::new(vec![
        echo_provider(vec!["commit-abc123".to_owned()]),
        greeting_provider(vec!["commit-def456".to_owned()]),
    ]);
    let toolset = composite
        .tools()
        .await
        .expect("the composite should succeed");

    let regrouped = CompositeToolProvider::new(vec![
        greeting_provider(vec!["commit-def456".to_owned()]),
        echo_provider(vec!["commit-abc123".to_owned()]),
    ]);
    assert_eq!(
        toolset.version(),
        regrouped
            .tools()
            .await
            .expect("the regrouped composite should succeed")
            .version(),
        "regrouping providers preserves the combined version"
    );
    let without_provenance = CompositeToolProvider::new(vec![
        echo_provider(Vec::new()),
        greeting_provider(Vec::new()),
    ]);
    assert_ne!(
        toolset.version(),
        without_provenance
            .tools()
            .await
            .expect("the composite without provenance should succeed")
            .version(),
        "preserved constituent provenance changes the derived version"
    );
}

#[tokio::test]
async fn a_composite_provider_rejects_duplicate_names_across_members() {
    let composite =
        CompositeToolProvider::new(vec![echo_provider(Vec::new()), duplicate_name_provider()]);

    assert!(matches!(
        composite.tools().await,
        Err(DiscoveryError::DuplicateToolName { name }) if name.as_str() == "echo"
    ));
}

#[tokio::test]
async fn a_composite_provider_propagates_a_member_failure() {
    let composite = CompositeToolProvider::new(vec![
        greeting_provider(Vec::new()),
        duplicate_name_provider(),
    ]);

    assert!(matches!(
        composite.tools().await,
        Err(DiscoveryError::DuplicateToolName { name }) if name.as_str() == "echo"
    ));
}

#[tokio::test]
async fn an_empty_composite_provider_discovers_an_empty_toolset() {
    let composite = CompositeToolProvider::new(Vec::new());
    let toolset = composite
        .tools()
        .await
        .expect("the empty composite should succeed");
    assert_eq!(toolset.tools().count(), 0);
}
