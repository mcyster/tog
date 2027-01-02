use schemars::schema_for;
use serde::Deserialize;
use tog_tool::{ToolDefinition, ToolName, Toolset, ToolsetDefinition};

use super::render_tools_page;
use crate::remote::RemoteToolset;

#[derive(Deserialize, schemars::JsonSchema)]
struct TestParameters {}

#[test]
fn the_page_lists_every_tool_with_its_description_and_schema() {
    let toolset = RemoteToolset::new_toolset().expect("the remote toolset should build");
    let page = render_tools_page(toolset.definition());
    for name in ["tog_ping", "tog_status", "tog_echo", "tog_request_get"] {
        assert!(page.contains(name), "the page should list {name}");
    }
    assert!(page.contains("Request (JSON)"));
    assert!(page.contains("Execute"));
    assert!(page.contains("textContent"));
    assert!(!page.contains("innerHTML"));
}

#[test]
fn the_page_escapes_tool_descriptions_and_schemas() {
    let definition = ToolDefinition::try_new(
        ToolName::try_new("tog_test".to_owned()).expect("the tool name should be valid"),
        Some("<script>alert(1)</script>".to_owned()),
        schema_for!(TestParameters),
        None,
    )
    .expect("the tool definition should be valid");
    let toolset = ToolsetDefinition::try_new(vec![definition]).expect("the toolset should build");
    let page = render_tools_page(&toolset);
    assert!(page.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!page.contains("<script>alert(1)</script>"));
}
