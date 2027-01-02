use serde_json::{Value, json};

use tog_tool::FailureCategory;

use super::{ToolExecutor, ToolInvocation};
use crate::remote::RemoteToolset;

fn executor() -> ToolExecutor {
    let toolset = RemoteToolset::new_toolset().expect("the remote toolset should build");
    ToolExecutor::new(Box::new(toolset))
}

fn invocation(value: Value) -> ToolInvocation {
    serde_json::from_value(value).expect("the invocation should deserialize")
}

#[tokio::test]
async fn executes_a_named_tool_with_its_arguments() {
    let executor = executor();
    let result = executor
        .execute(invocation(json!({
            "name": "tog_echo",
            "arguments": { "message": "hello from the executor" }
        })))
        .await
        .expect("the tool should execute");
    assert_eq!(result["message"], "hello from the executor");
}

#[tokio::test]
async fn reports_an_unknown_tool_as_a_problem() {
    let executor = executor();
    let failure = executor
        .execute(invocation(json!({ "name": "tog_nope", "arguments": {} })))
        .await
        .expect_err("an unknown tool should fail");
    assert_eq!(failure.category(), FailureCategory::UnknownTool);
    assert!(failure.message().contains("tog_nope"));
}

#[tokio::test]
async fn missing_arguments_default_to_an_empty_object() {
    let executor = executor();
    let result = executor
        .execute(invocation(json!({ "name": "tog_ping" })))
        .await
        .expect("ping should execute without arguments");
    assert_eq!(result["pong"], "pong");
}

#[test]
fn rejects_non_object_arguments() {
    let error = serde_json::from_value::<ToolInvocation>(json!({
        "name": "tog_echo",
        "arguments": [1, 2]
    }))
    .expect_err("non-object arguments should be rejected");
    assert!(
        error
            .to_string()
            .contains("arguments must be a JSON object")
    );
}

#[test]
fn rejects_a_missing_or_blank_name() {
    let missing = serde_json::from_value::<ToolInvocation>(json!({ "arguments": {} }))
        .expect_err("a missing name should be rejected");
    assert!(missing.to_string().contains("name"));

    let blank = serde_json::from_value::<ToolInvocation>(json!({ "name": "  " }))
        .expect_err("a blank name should be rejected");
    assert!(blank.to_string().contains("name"));
}
