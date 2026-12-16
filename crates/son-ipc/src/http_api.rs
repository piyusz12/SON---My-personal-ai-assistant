//! Local HTTP/JSON IPC endpoint powered by `axum`.
//!
//! Role in SON: Exposes `GET /health` (unauthenticated health snapshot from `HealthMonitor`)
//! and `POST /ipc` (authenticated JSON `IpcMessageEnvelope` dispatch via `ProtocolDispatcher`).
//! Invariants:
//! - Request bodies are capped at `MAX_HTTP_IPC_BYTES` (10 MiB).
//! - `POST /ipc` checks `SON_IPC_TOKEN` on every request via `Authorization: Bearer`,
//!   `X-Son-Token`, or payload `auth_token`.

use crate::dispatcher::ProtocolDispatcher;
use crate::validate_local_http_headers;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use son_core::{IpcMessageEnvelope, IpcResponseEnvelope};
use son_runtime::HealthMonitor;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

const MAX_HTTP_IPC_BYTES: usize = 10 * 1024 * 1024;

/// Shared Axum handler state holding the IPC dispatcher and runtime health monitor.
#[derive(Clone)]
struct ApiState {
    dispatcher: Arc<ProtocolDispatcher>,
    health: Arc<HealthMonitor>,
}

/// Lightweight local `axum` HTTP health & JSON dispatch endpoint (`127.0.0.1:8766`).
pub async fn serve_http(
    bind_addr: String,
    dispatcher: Arc<ProtocolDispatcher>,
    health: Arc<HealthMonitor>,
    shutdown: CancellationToken,
) -> std::io::Result<()> {
    let listener = TcpListener::bind(&bind_addr).await?;
    serve_http_listener(listener, dispatcher, health, shutdown).await
}

/// Serve HTTP IPC using an already-bound loopback listener.
///
/// Keeping listener ownership with the caller makes integration tests race-free:
/// a test can bind `127.0.0.1:0`, discover the assigned port, and hand the same
/// socket to Axum rather than releasing it and trying to bind it again.
pub async fn serve_http_listener(
    listener: TcpListener,
    dispatcher: Arc<ProtocolDispatcher>,
    health: Arc<HealthMonitor>,
    shutdown: CancellationToken,
) -> std::io::Result<()> {
    let state = ApiState { dispatcher, health };
    let app = Router::new()
        .route("/health", get(health_handler))
        .route("/ipc", post(ipc_handler))
        .layer(DefaultBodyLimit::max(MAX_HTTP_IPC_BYTES))
        .with_state(state);

    let addr = listener.local_addr()?;
    tracing::info!(%addr, "SON local HTTP API listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(async move { shutdown.cancelled().await })
        .await
}

/// `GET /health` — returns the latest component health snapshot after DNS-rebinding & Origin checks.
async fn health_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
) -> (StatusCode, HeaderMap, Json<Value>) {
    let sec_headers = security_response_headers();
    if let Err(msg) = check_http_origin_and_host(&headers) {
        return (
            StatusCode::FORBIDDEN,
            sec_headers,
            Json(json!({ "status": "FORBIDDEN", "message": msg })),
        );
    }
    (
        StatusCode::OK,
        sec_headers,
        Json(json!(state.health.snapshot())),
    )
}

fn check_http_origin_and_host(headers: &HeaderMap) -> Result<(), &'static str> {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    validate_local_http_headers(host, origin)
}

fn security_response_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::HeaderName::from_static("x-frame-options"),
        HeaderValue::from_static("DENY"),
    );
    h
}

/// Extracts the IPC auth token from `Authorization: Bearer ...`, `x-son-token`, or JSON `payload.auth_token`.
fn extract_http_token<'a>(headers: &'a HeaderMap, env: &'a IpcMessageEnvelope) -> Option<&'a str> {
    if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if let Some(bearer) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        {
            return Some(bearer.trim());
        }
    }
    if let Some(tok) = headers.get("x-son-token").and_then(|v| v.to_str().ok()) {
        return Some(tok.trim());
    }
    env.payload
        .as_ref()
        .and_then(|p| p.get("auth_token"))
        .and_then(|v| v.as_str())
}

/// `POST /ipc` — enforces Host/Origin DNS-rebinding & CSRF checks plus `SON_IPC_TOKEN` auth.
async fn ipc_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(env): Json<IpcMessageEnvelope>,
) -> (StatusCode, HeaderMap, Json<Value>) {
    let sec_headers = security_response_headers();
    if let Err(msg) = check_http_origin_and_host(&headers) {
        let mut resp = IpcResponseEnvelope::ok(
            &env.request_id,
            &env.action,
            json!({
                "status": "FORBIDDEN",
                "message": msg,
            }),
        );
        resp.error = Some(msg.to_string());
        return (StatusCode::FORBIDDEN, sec_headers, Json(json!(resp)));
    }
    // Constant-time token check happens per request since HTTP is stateless.
    if !ProtocolDispatcher::verify_ipc_token(extract_http_token(&headers, &env)) {
        let mut resp = IpcResponseEnvelope::ok(
            &env.request_id,
            &env.action,
            json!({
                "status": "UNAUTHORIZED",
                "message": "Invalid or missing SON IPC token."
            }),
        );
        resp.error = Some("UNAUTHORIZED".to_string());
        return (StatusCode::UNAUTHORIZED, sec_headers, Json(json!(resp)));
    }
    let resp = state.dispatcher.dispatch_envelope(env).await;
    (StatusCode::OK, sec_headers, Json(json!(resp)))
}
