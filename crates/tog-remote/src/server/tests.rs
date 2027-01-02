use std::sync::Arc;

use axum::body::Body;
use axum::body::to_bytes;
use axum::http::header;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::{MAXIMUM_REQUEST_BODY_BYTES, ServerState, build_app};
use crate::execution::ToolExecutor;
use crate::remote::RemoteToolset;
use crate::secret::CapabilitySecret;

fn app() -> (axum::Router, CapabilitySecret) {
    let secret = CapabilitySecret::generate();
    let toolset = RemoteToolset::new_toolset().expect("the remote toolset should build");
    let executor = Arc::new(ToolExecutor::new(Box::new(toolset)));
    let app = build_app(ServerState::new(secret.clone(), executor));
    (app, secret)
}

async fn send(app: &axum::Router, request: Request<Body>) -> Response {
    app.clone()
        .oneshot(request)
        .await
        .expect("the server should respond")
}

async fn response_json(response: Response) -> Value {
    let body = to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("the response body should be readable");
    serde_json::from_slice(&body).expect("the response body should be JSON")
}

fn get(path: &str) -> Request<Body> {
    Request::builder()
        .uri(path)
        .body(Body::empty())
        .expect("the request should build")
}

fn post_json(path: &str, body: &[u8]) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_vec()))
        .expect("the request should build")
}

fn invocation_body(invocation: &Value) -> Vec<u8> {
    serde_json::to_vec(invocation).expect("the invocation should serialize")
}

#[tokio::test]
async fn serves_the_tools_page_for_the_capability_secret() {
    let (app, secret) = app();
    let response = send(&app, get(&format!("/{}/tools.html", secret.as_str()))).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("the page body should be readable");
    let page = String::from_utf8(body.to_vec()).expect("the page should be UTF-8");
    assert!(page.contains("tog-remote tools"));
    assert!(page.contains("tog_echo"));
    assert!(page.contains("Request (JSON)"));
}

#[tokio::test]
async fn rejects_missing_or_incorrect_secrets_with_not_found() {
    let (app, _secret) = app();
    let wrong = send(&app, get("/wrong-secret/tools.html")).await;
    assert_eq!(wrong.status(), StatusCode::NOT_FOUND);
    let missing = send(&app, get("/tools.html")).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    let wrong_tools = send(
        &app,
        post_json(
            "/wrong-secret/tools",
            &invocation_body(&json!({ "name": "tog_ping", "arguments": {} })),
        ),
    )
    .await;
    assert_eq!(wrong_tools.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn executes_tools_over_http_with_utf8_echo_round_trips() {
    let (app, secret) = app();
    let path = format!("/{}/tools", secret.as_str());
    let echoed = send(
        &app,
        post_json(
            &path,
            &invocation_body(&json!({
                "name": "tog_echo",
                "arguments": { "message": "héllo 🎉 wörld" }
            })),
        ),
    )
    .await;
    assert_eq!(echoed.status(), StatusCode::OK);
    let echoed = response_json(echoed).await;
    let id = echoed["result"]["id"]
        .as_str()
        .expect("echo should return an identifier");
    assert_eq!(echoed["result"]["message"], "héllo 🎉 wörld");

    let retrieved = send(
        &app,
        post_json(
            &path,
            &invocation_body(&json!({
                "name": "tog_request_get",
                "arguments": { "id": id }
            })),
        ),
    )
    .await;
    assert_eq!(retrieved.status(), StatusCode::OK);
    let retrieved = response_json(retrieved).await;
    assert_eq!(retrieved["result"], echoed["result"]);
}

#[tokio::test]
async fn reports_unknown_tools_as_structured_errors() {
    let (app, secret) = app();
    let path = format!("/{}/tools", secret.as_str());
    let response = send(
        &app,
        post_json(
            &path,
            &invocation_body(&json!({ "name": "tog_nope", "arguments": {} })),
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["error"]["kind"], "unknown_tool");
}

#[tokio::test]
async fn rejects_malformed_requests() {
    let (app, secret) = app();
    let path = format!("/{}/tools", secret.as_str());

    let malformed = send(&app, post_json(&path, b"not json")).await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);

    let missing_name = send(
        &app,
        post_json(&path, &invocation_body(&json!({ "arguments": {} }))),
    )
    .await;
    assert_eq!(missing_name.status(), StatusCode::BAD_REQUEST);

    let non_object_arguments = send(
        &app,
        post_json(
            &path,
            &invocation_body(&json!({ "name": "tog_echo", "arguments": [1, 2] })),
        ),
    )
    .await;
    assert_eq!(non_object_arguments.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn requires_an_application_json_content_type() {
    let (app, secret) = app();
    let request = Request::builder()
        .method("POST")
        .uri(format!("/{}/tools", secret.as_str()))
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from(invocation_body(
            &json!({ "name": "tog_ping", "arguments": {} }),
        )))
        .expect("the request should build");
    let response = send(&app, request).await;
    assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn rejects_request_bodies_over_the_size_limit() {
    let (app, secret) = app();
    let oversized = vec![b'x'; MAXIMUM_REQUEST_BODY_BYTES + 1];
    let request = Request::builder()
        .method("POST")
        .uri(format!("/{}/tools", secret.as_str()))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(oversized))
        .expect("the request should build");
    let response = send(&app, request).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn applies_security_headers_to_every_response() {
    let (app, secret) = app();
    let page = send(&app, get(&format!("/{}/tools.html", secret.as_str()))).await;
    assert_eq!(
        page.headers().get(header::CACHE_CONTROL),
        Some(&header::HeaderValue::from_static("no-store"))
    );
    assert_eq!(
        page.headers().get(header::REFERRER_POLICY),
        Some(&header::HeaderValue::from_static("no-referrer"))
    );

    let rejected = send(&app, get("/wrong-secret/tools.html")).await;
    assert_eq!(
        rejected.headers().get(header::CACHE_CONTROL),
        Some(&header::HeaderValue::from_static("no-store"))
    );
}
