//! Local HTTP/JSON IPC endpoint powered by `axum`.
//!
//! Role in SON: Exposes `GET /health` (unauthenticated health snapshot from `HealthMonitor`)
//! and `POST /ipc` (authenticated JSON `IpcMessageEnvelope` dispatch via `ProtocolDispatcher`).
//! Invariants:
//! - Request bodies are capped at `MAX_HTTP_IPC_BYTES` (10 MiB).
//! - `POST /ipc` checks `SON_IPC_TOKEN` on every request via `Authorization: Bearer`,
//!   `X-Son-Token`, or payload `auth_token`.

use crate::dispatcher::ProtocolDispatcher;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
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

/// `GET /health` — returns the latest component health snapshot without requiring IPC auth.
async fn health_handler(State(state): State<ApiState>) -> Json<Value> {
    Json(json!(state.health.snapshot()))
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

/// `POST /ipc` — verifies `SON_IPC_TOKEN` (if configured) and dispatches the envelope.
async fn ipc_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(env): Json<IpcMessageEnvelope>,
) -> (StatusCode, Json<Value>) {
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
        return (StatusCode::UNAUTHORIZED, Json(json!(resp)));
    }
    let resp = state.dispatcher.dispatch_envelope(env).await;
    (StatusCode::OK, Json(json!(resp)))
}
