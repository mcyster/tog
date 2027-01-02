use serde_json::{Value, json};

use tog_tool::{FailureCategory, OperationFailure, ToolName, Toolset};

use super::RemoteToolset;

async fn execute_tool(
    toolset: &dyn Toolset,
    name: &str,
    arguments: Value,
) -> Result<Value, OperationFailure> {
    let name = ToolName::try_new(name.to_owned()).expect("the tool name should be valid");
    let tool = toolset
        .get(&name)
        .expect("the tool should be in the toolset");
    tool.execute(arguments).await
}

#[tokio::test]
async fn the_toolset_offers_the_experimental_tools() {
    let toolset = RemoteToolset::new_toolset().expect("the remote toolset should build");
    let names: Vec<String> = toolset
        .definition()
        .tools()
        .iter()
        .map(|definition| definition.name().to_string())
        .collect();
    assert_eq!(
        names,
        ["tog_ping", "tog_status", "tog_echo", "tog_request_get"]
    );
}

#[tokio::test]
async fn ping_reports_connectivity() {
    let toolset = RemoteToolset::new_toolset().expect("the remote toolset should build");
    let result = execute_tool(&toolset, "tog_ping", json!({}))
        .await
        .expect("ping should succeed");
    assert_eq!(result["pong"], "pong");
    assert!(result["time"].is_string());
}

#[tokio::test]
async fn status_reports_time_uptime_and_a_fresh_nonce() {
    let toolset = RemoteToolset::new_toolset().expect("the remote toolset should build");
    let first = execute_tool(&toolset, "tog_status", json!({}))
        .await
        .expect("status should succeed");
    let second = execute_tool(&toolset, "tog_status", json!({}))
        .await
        .expect("status should succeed");
    assert!(first["time"].is_string());
    assert!(first["uptime_seconds"].is_number());
    assert!(first["nonce"].is_string());
    assert_ne!(first["nonce"], second["nonce"]);
}

#[tokio::test]
async fn echo_and_retrieval_preserve_multiline_utf8_messages() {
    let toolset = RemoteToolset::new_toolset().expect("the remote toolset should build");
    let message = "héllo wörld\n日本語 🎉 & <script> =";
    let echoed = execute_tool(&toolset, "tog_echo", json!({ "message": message }))
        .await
        .expect("echo should succeed");
    let id = echoed["id"]
        .as_str()
        .expect("echo should return an identifier");
    assert_eq!(echoed["message"], message);
    assert!(echoed["time"].is_string());

    let retrieved = execute_tool(&toolset, "tog_request_get", json!({ "id": id }))
        .await
        .expect("retrieval should succeed");
    assert_eq!(retrieved, echoed);
}

#[tokio::test]
async fn requesting_an_unknown_identifier_fails() {
    let toolset = RemoteToolset::new_toolset().expect("the remote toolset should build");
    let failure = execute_tool(&toolset, "tog_request_get", json!({ "id": "req_missing" }))
        .await
        .expect_err("an unknown identifier should fail");
    assert_eq!(failure.category(), FailureCategory::InvalidArguments);
}

#[tokio::test]
async fn echo_rejects_a_non_string_message() {
    let toolset = RemoteToolset::new_toolset().expect("the remote toolset should build");
    let failure = execute_tool(&toolset, "tog_echo", json!({ "message": 7 }))
        .await
        .expect_err("a non-string message should fail");
    assert_eq!(failure.category(), FailureCategory::InvalidArguments);
}
