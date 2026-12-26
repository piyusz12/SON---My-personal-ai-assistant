//! Local WebSocket IPC gateway for streaming `EventBus` events and handling RPC envelopes.
//!
//! Role in SON: Bridges companion UI / external local WebSocket clients to `ProtocolDispatcher`
//! and `EventBus` broadcasts.
//! Invariants:
//! - Bounded to `MAX_CONCURRENT_WS_CLIENTS` (32) and `MAX_WS_PAYLOAD_BYTES` (10 MiB).
//! - If `SON_IPC_TOKEN` is set, outbound `EventBus` pushes and non-`handshake`/`ping` actions
//!   are suppressed until the client authenticates via `handshake`.

use crate::dispatcher::ProtocolDispatcher;
use crate::validate_local_http_headers;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use son_core::{IpcMessageEnvelope, IpcResponseEnvelope};
use son_runtime::EventBus;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

const MAX_CONCURRENT_WS_CLIENTS: usize = 32;
const MAX_WS_PAYLOAD_BYTES: usize = 10 * 1024 * 1024;
static ACTIVE_WS_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

/// Returns the current number of active WebSocket IPC client connections.
pub fn active_ws_connections() -> usize {
    ACTIVE_WS_CONNECTIONS.load(Ordering::Relaxed)
}

/// RAII guard that decrements `ACTIVE_WS_CONNECTIONS` when a WebSocket task ends.
struct WsConnGuard;
impl Drop for WsConnGuard {
    fn drop(&mut self) {
        ACTIVE_WS_CONNECTIONS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Local WebSocket gateway (`ws://127.0.0.1:8765`) streaming `EventBus` updates
/// and serving JSON envelopes to companion / future mobile clients.
pub async fn serve_websocket(
    bind_addr: String,
    dispatcher: Arc<ProtocolDispatcher>,
    events: Arc<EventBus>,
    shutdown: CancellationToken,
) -> std::io::Result<()> {
    let listener = TcpListener::bind(&bind_addr).await?;
    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_WS_CLIENTS));
    tracing::info!(addr = %bind_addr, "SON WebSocket gateway listening");

    loop {
        tokio::select! {
            _ = shutdown.cancelled() => break,
            accepted = listener.accept() => {
                let Ok((stream, _peer)) = accepted else {
                    continue;
                };
                let Ok(permit) = Arc::clone(&semaphore).try_acquire_owned() else {
                    drop(stream);
                    continue;
                };
                let disp = Arc::clone(&dispatcher);
                let mut rx = events.subscribe();
                let tok = shutdown.clone();
                let token_required = std::env::var("SON_IPC_TOKEN")
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false);
                tokio::spawn(async move {
                    let _permit = permit;
                    ACTIVE_WS_CONNECTIONS.fetch_add(1, Ordering::Relaxed);
                    let _conn_guard = WsConnGuard;
                    #[allow(clippy::result_large_err)]
                    let ws_res = accept_hdr_async(stream, |req: &Request, resp: Response| {
                        let host = req.headers().get("host").and_then(|v| v.to_str().ok());
                        let origin = req.headers().get("origin").and_then(|v| v.to_str().ok());
                        if let Err(msg) = validate_local_http_headers(host, origin) {
                            let mut err_resp = ErrorResponse::new(Some(msg.to_string()));
                            *err_resp.status_mut() = StatusCode::FORBIDDEN;
                            return Err(err_resp);
                        }
                        Ok(resp)
                    })
                    .await;
                    let Ok(ws_stream) = ws_res else {
                        return;
                    };
                    let mut authenticated = !token_required;
                    let (mut write, mut read) = ws_stream.split();
                    loop {
                        tokio::select! {
                            _ = tok.cancelled() => break,
                            // Guard `rx.recv()` with `if authenticated` so unauthenticated sockets
                            // cannot observe internal EventBus telemetry or workflow broadcasts.
                            Ok(evt) = rx.recv(), if authenticated => {
                                if let Ok(txt) = serde_json::to_string(&evt) {
                                    if write.send(Message::Text(txt.into())).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            msg_opt = read.next() => {
                                match msg_opt {
                                    Some(Ok(Message::Text(txt))) => {
                                        // Reject oversized text frames before parsing JSON.
                                        if txt.len() > MAX_WS_PAYLOAD_BYTES {
                                            break;
                                        }
                                        if let Ok(env) = serde_json::from_str::<IpcMessageEnvelope>(&txt) {
                                            // Enforce handshake gate before dispatching privileged actions.
                                            if !authenticated && env.action != "handshake" && env.action != "ping" {
                                                let mut denied = IpcResponseEnvelope::ok(
                                                    &env.request_id,
                                                    &env.action,
                                                    json!({
                                                        "status": "UNAUTHORIZED",
                                                        "message": "Authenticate via handshake before sending actions."
                                                    }),
                                                );
                                                denied.error = Some("UNAUTHORIZED".to_string());
                                                if let Ok(out) = serde_json::to_string(&denied) {
                                                    let _ = write.send(Message::Text(out.into())).await;
                                                }
                                                continue;
                                            }
                                            let is_hs = env.action == "handshake";
                                            let resp = disp.dispatch_envelope(env).await;
                                            if is_hs
                                                && resp.payload.get("status").and_then(|v| v.as_str())
                                                    == Some("AUTHENTICATED")
                                            {
                                                authenticated = true;
                                            }
                                            if let Ok(out) = serde_json::to_string(&resp) {
                                                let _ = write.send(Message::Text(out.into())).await;
                                            }
                                        }
                                    }
                                    Some(Ok(Message::Close(_))) | None => break,
                                    _ => {}
                                }
                            }
                        }
                    }
                });
            }
        }
    }
    Ok(())
}
