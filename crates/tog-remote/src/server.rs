#[cfg(test)]
mod tests;

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Path, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderValue, REFERRER_POLICY};
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::{get, post};
use serde_json::{Value, json};

use crate::execution::{ToolExecutor, ToolInvocation};
use crate::page::render_tools_page;
use crate::secret::CapabilitySecret;

const MAXIMUM_REQUEST_BODY_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub struct ServerState {
    secret: CapabilitySecret,
    executor: Arc<ToolExecutor>,
}

impl ServerState {
    pub fn new(secret: CapabilitySecret, executor: Arc<ToolExecutor>) -> Self {
        Self { secret, executor }
    }
}

pub fn build_app(state: ServerState) -> Router {
    Router::new()
        .route("/{secret}/tools.html", get(tools_page))
        .route("/{secret}/tools", post(execute_tool))
        .fallback(not_found)
        .layer(axum::middleware::from_fn(security_headers))
        .with_state(state)
}

async fn tools_page(
    Path(requested_secret): Path<String>,
    State(state): State<ServerState>,
) -> Response {
    if requested_secret != state.secret.as_str() {
        return not_found().await;
    }
    let page = render_tools_page(state.executor.toolset_definition());
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Body::from(page))
        .expect("the tools page response should build")
}

async fn execute_tool(
    Path(requested_secret): Path<String>,
    State(state): State<ServerState>,
    request: Request,
) -> Response {
    if requested_secret != state.secret.as_str() {
        return not_found().await;
    }
    if !declares_json_content_type(request.headers()) {
        return json_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "the request must declare a Content-Type of application/json".to_owned(),
        );
    }
    let body = match to_bytes(request.into_body(), MAXIMUM_REQUEST_BODY_BYTES).await {
        Ok(body) => body,
        Err(_) => {
            return json_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "the request body exceeds the size limit".to_owned(),
            );
        }
    };
    let invocation: ToolInvocation = match serde_json::from_slice(&body) {
        Ok(invocation) => invocation,
        Err(error) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid tool invocation: {error}"),
            );
        }
    };
    match state.executor.execute(invocation).await {
        Ok(result) => json_response(StatusCode::OK, &json!({ "result": result })),
        Err(failure) => json_response(
            StatusCode::OK,
            &json!({
                "error": {
                    "kind": failure.category(),
                    "message": failure.message(),
                }
            }),
        ),
    }
}

async fn not_found() -> Response {
    json_error(StatusCode::NOT_FOUND, "not found".to_owned())
}

async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(
        HeaderName::from_static("x-robots-tag"),
        HeaderValue::from_static("noindex"),
    );
    response
}

fn declares_json_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case("application/json"))
}

fn json_error(status: StatusCode, message: String) -> Response {
    json_response(status, &json!({ "error": { "message": message } }))
}

fn json_response(status: StatusCode, value: &Value) -> Response {
    let body = serde_json::to_vec(value).expect("the JSON response should serialize");
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .expect("the JSON response should build")
}
