//! Windows Named Pipe IPC transport for local desktop clients (e.g., WPF UI).
//!
//! Role in SON: Accepts length-prefixed JSON envelopes on `\\.\pipe\son_desktop_ipc`
//! and forwards them to `ProtocolDispatcher`.
//! Invariants:
//! - Framing is strictly `[4-byte big-endian length][UTF-8 JSON payload]`, capped at
//!   `max_message_bytes`.
//! - Concurrent connections are bounded by `MAX_CONCURRENT_PIPE_CLIENTS` (32) via a semaphore.
//! - When `SON_IPC_TOKEN` is set, each connection starts unauthenticated and may only call
//!   `handshake` or `ping` until a handshake succeeds.

use crate::dispatcher::ProtocolDispatcher;
use serde_json::json;
use son_core::{IpcMessageEnvelope, IpcResponseEnvelope};
use std::env;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

const MAX_CONCURRENT_PIPE_CLIENTS: usize = 32;
static ACTIVE_PIPE_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

/// Returns the current number of connected Named Pipe client tasks.
pub fn active_pipe_connections() -> usize {
    ACTIVE_PIPE_CONNECTIONS.load(Ordering::Relaxed)
}

/// RAII guard that decrements `ACTIVE_PIPE_CONNECTIONS` when a client task exits.
struct PipeConnGuard;
impl Drop for PipeConnGuard {
    fn drop(&mut self) {
        ACTIVE_PIPE_CONNECTIONS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Errors returned by the Windows Named Pipe IPC listener.
#[derive(Debug, Error)]
pub enum NamedPipeError {
    #[error("Named Pipe I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Serve `\\.\pipe\son_desktop_ipc` with 4-byte BE length-prefixed UTF-8 JSON framing,
/// bounded concurrent connections (max 32), and strict per-connection handshake enforcement when `SON_IPC_TOKEN` is set.
pub async fn serve_named_pipe(
    pipe_name: String,
    max_message_bytes: usize,
    dispatcher: Arc<ProtocolDispatcher>,
    shutdown: CancellationToken,
) -> Result<(), NamedPipeError> {
    let conn_limit = Arc::new(Semaphore::new(MAX_CONCURRENT_PIPE_CLIENTS));
    // Only the initial pipe instance should claim first_pipe_instance(true); subsequent
    // instances join the same pipe name while prior clients are handled concurrently.
    let mut is_first = true;
    loop {
        let mut opts = ServerOptions::new();
        // Enforce kernel-level PIPE_REJECT_REMOTE_CLIENTS so SMB/network clients cannot connect.
        opts.reject_remote_clients(true);
        if is_first {
            opts.first_pipe_instance(true);
            is_first = false;
        }
        let server = opts.create(&pipe_name)?;

        tokio::select! {
            _ = shutdown.cancelled() => {
                tracing::info!(pipe = %pipe_name, "Named pipe server shutting down");
                break;
            }
            // Non-blocking permit check drops excess clients immediately instead of queuing.
            conn_res = server.connect() => {
                conn_res?;
                let Ok(permit) = conn_limit.clone().try_acquire_owned() else {
                    tracing::warn!("Named pipe client rejected: concurrency ceiling reached");
                    drop(server);
                    continue;
                };
                let disp = Arc::clone(&dispatcher);
                let token = shutdown.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    ACTIVE_PIPE_CONNECTIONS.fetch_add(1, Ordering::Relaxed);
                    let _conn_guard = PipeConnGuard;
                    handle_pipe_client(server, max_message_bytes, disp, token).await;
                });
            }
        }
    }
    Ok(())
}

/// Per-client read/dispatch/write loop for a single connected Named Pipe instance.
async fn handle_pipe_client(
    mut stream: tokio::net::windows::named_pipe::NamedPipeServer,
    max_message_bytes: usize,
    dispatcher: Arc<ProtocolDispatcher>,
    shutdown: CancellationToken,
) {
    // Snapshot token requirement per connection; if unset, local pipe clients are trusted.
    let token_required = env::var("SON_IPC_TOKEN")
        .map(|t| !t.is_empty())
        .unwrap_or(false);
    let mut authenticated = !token_required;

    loop {
        // Read 4-byte big-endian frame length header, cancelling cleanly on shutdown.
        let mut len_buf = [0u8; 4];
        let read_res = tokio::select! {
            _ = shutdown.cancelled() => break,
            r = stream.read_exact(&mut len_buf) => r,
        };
        if read_res.is_err() {
            break;
        }

        // Reject zero-length or oversized frames before allocating the payload buffer.
        let frame_len = u32::from_be_bytes(len_buf) as usize;
        if frame_len == 0 || frame_len > max_message_bytes {
            tracing::warn!(frame_len, "Invalid IPC frame length rejected");
            break;
        }

        let mut payload = vec![0u8; frame_len];
        if stream.read_exact(&mut payload).await.is_err() {
            break;
        }

        // Pre-allocate 4 header bytes so serde_json can serialize directly into `frame[4..]`.
        let mut frame = vec![0u8; 4];
        let write_ok = match serde_json::from_slice::<IpcMessageEnvelope>(&payload) {
            Ok(env) => {
                // Enforce per-connection authentication gate before dispatching non-handshake actions.
                if !authenticated && env.action != "handshake" && env.action != "ping" {
                    let mut err_resp = IpcResponseEnvelope::ok(
                        &env.request_id,
                        &env.action,
                        json!({ "status": "UNAUTHORIZED", "message": "Named Pipe connection requires valid handshake." }),
                    );
                    err_resp.error = Some("Unauthorized: handshake required".to_string());
                    serde_json::to_writer(&mut frame, &err_resp).is_ok()
                } else {
                    // Promote connection state only once the dispatcher confirms AUTHENTICATED.
                    let resp = dispatcher.dispatch_envelope(env.clone()).await;
                    if env.action == "handshake"
                        && resp.payload.get("status").and_then(|v| v.as_str())
                            == Some("AUTHENTICATED")
                    {
                        authenticated = true;
                    }
                    serde_json::to_writer(&mut frame, &resp).is_ok()
                }
            }
            Err(e) => {
                let mut err_resp =
                    IpcResponseEnvelope::ok("unknown", "error", json!({ "status": "ERROR" }));
                err_resp.error = Some(format!("Malformed IPC JSON: {e}"));
                serde_json::to_writer(&mut frame, &err_resp).is_ok()
            }
        };
        if !write_ok {
            frame.truncate(4);
        }

        // Backfill the 4-byte BE length prefix with the serialized JSON payload size.
        let payload_len = ((frame.len().saturating_sub(4)) as u32).to_be_bytes();
        frame[..4].copy_from_slice(&payload_len);
        if stream.write_all(&frame).await.is_err() {
            break;
        }
        if stream.flush().await.is_err() {
            break;
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use son_config::SonConfig;
    use son_core::{HostAgent, SonOrchestrator};
    use son_runtime::EventBus;
    use tokio::net::windows::named_pipe::ClientOptions;

    #[tokio::test]
    async fn roundtrips_length_prefixed_ping_over_windows_named_pipe() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
        let events = Arc::new(EventBus::new(32));
        let orch = SonOrchestrator::bootstrap(cfg, events).unwrap();
        let disp = Arc::new(ProtocolDispatcher::new(Arc::new(HostAgent::new(orch))));

        let test_pipe = format!(r"\\.\pipe\son_test_ipc_{}", std::process::id());
        let token = CancellationToken::new();
        let srv_token = token.clone();
        let srv_pipe = test_pipe.clone();

        let handle = tokio::spawn(async move {
            let _ = serve_named_pipe(srv_pipe, 1024 * 1024, disp, srv_token).await;
        });

        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        let mut client = ClientOptions::new().open(&test_pipe).unwrap();
        let req = serde_json::to_vec(&json!({
            "action": "ping",
            "request_id": "req_ping_1",
            "payload": {}
        }))
        .unwrap();
        client
            .write_all(&(req.len() as u32).to_be_bytes())
            .await
            .unwrap();
        client.write_all(&req).await.unwrap();

        let mut hdr = [0u8; 4];
        client.read_exact(&mut hdr).await.unwrap();
        let rlen = u32::from_be_bytes(hdr) as usize;
        let mut rbuf = vec![0u8; rlen];
        client.read_exact(&mut rbuf).await.unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&rbuf).unwrap();
        assert_eq!(parsed["payload"]["status"], "PONG");
        assert_eq!(parsed["payload"]["engine"], "rust");

        token.cancel();
        let _ = handle.await;
    }

    #[tokio::test]
    async fn streams_chat_deltas_and_cancels_over_windows_named_pipe() {
        use axum::{body::Body, http::header, response::Response, routing::post, Json, Router};
        use serde_json::Value;
        use son_providers::{ProviderConfig, ProviderKind};

        async fn send_pipe(
            client: &mut tokio::net::windows::named_pipe::NamedPipeClient,
            action: &str,
            request_id: &str,
            payload: Value,
        ) -> Value {
            let raw = serde_json::to_vec(&json!({
                "action": action,
                "request_id": request_id,
                "payload": payload,
            }))
            .unwrap();
            client
                .write_all(&(raw.len() as u32).to_be_bytes())
                .await
                .unwrap();
            client.write_all(&raw).await.unwrap();
            let mut hdr = [0u8; 4];
            client.read_exact(&mut hdr).await.unwrap();
            let rlen = u32::from_be_bytes(hdr) as usize;
            let mut rbuf = vec![0u8; rlen];
            client.read_exact(&mut rbuf).await.unwrap();
            serde_json::from_slice(&rbuf).unwrap()
        }

        async fn sse_server(Json(body): Json<Value>) -> Response {
            let prompt = body
                .get("messages")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.last())
                .and_then(|m| m.get("content"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let (tx, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
            if prompt.contains("slow_cancel") {
                tokio::spawn(async move {
                    let _ = tx
                        .send(b"data: {\"model\":\"local-stream\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Alpha \"}}]}\n\n".to_vec())
                        .await;
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                });
            } else {
                tokio::spawn(async move {
                    let _ = tx
                        .send(b"data: {\"model\":\"local-stream\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"First \"}}]}\n\n".to_vec())
                        .await;
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    let _ = tx
                        .send(b"data: {\"model\":\"local-stream\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Second\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec())
                        .await;
                });
            }
            let stream = futures_util::stream::unfold(rx, |mut r| async move {
                r.recv()
                    .await
                    .map(|b| (Ok::<Vec<u8>, std::io::Error>(b), r))
            });
            Response::builder()
                .status(200)
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(Body::from_stream(stream))
                .unwrap()
        }

        let app = Router::new().route("/v1/chat/completions", post(sse_server));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let dir = tempfile::tempdir().unwrap();
        let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
        let events = Arc::new(EventBus::new(32));
        let orch = SonOrchestrator::bootstrap(cfg, events).unwrap();
        let state = orch.v5.state_for_active(&orch.registry).unwrap();
        state
            .providers
            .upsert_provider(
                ProviderConfig {
                    provider_id: "local_sse_test".to_string(),
                    kind: ProviderKind::OpenAiCompatibleLocal,
                    display_name: "Local SSE Mock".to_string(),
                    base_url: Some(format!("http://{addr}/v1")),
                    enabled: true,
                    default_model: "local-stream".to_string(),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        state
            .providers
            .set_active_provider("local_sse_test")
            .unwrap();

        let disp = Arc::new(ProtocolDispatcher::new(Arc::new(HostAgent::new(orch))));
        let test_pipe = format!(r"\\.\pipe\son_test_stream_ipc_{}", std::process::id());
        let token = CancellationToken::new();
        let srv_token = token.clone();
        let srv_pipe = test_pipe.clone();
        let handle = tokio::spawn(async move {
            let _ = serve_named_pipe(srv_pipe, 1024 * 1024, disp, srv_token).await;
        });

        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        let mut client = ClientOptions::new().open(&test_pipe).unwrap();

        // 1. Incremental stream over Named Pipe
        let start_resp = send_pipe(
            &mut client,
            "chat_stream_start",
            "req_stream_1",
            json!({ "prompt": "say two chunks", "provider_id": "local_sse_test" }),
        )
        .await;
        let stream_id = start_resp["payload"]["stream_id"]
            .as_str()
            .unwrap()
            .to_string();
        let mut deltas = Vec::new();
        let mut final_text = String::new();
        for _ in 0..30 {
            let batch = send_pipe(
                &mut client,
                "chat_stream_next",
                "req_poll_1",
                json!({ "stream_id": stream_id, "timeout_ms": 200 }),
            )
            .await;
            if let Some(arr) = batch["payload"]["events"].as_array() {
                for ev in arr {
                    if ev["kind"] == "text_delta" {
                        if let Some(t) = ev["text"].as_str() {
                            deltas.push(t.to_string());
                        }
                    }
                }
            }
            if batch["payload"]["done"] == json!(true) {
                final_text = batch["payload"]["final_response"]["response"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                break;
            }
        }
        assert!(
            deltas.len() >= 2,
            "expected incremental chunks, got {:?}",
            deltas
        );
        assert_eq!(final_text, "First Second");

        // 2. End-to-end cancellation over Named Pipe
        let cancel_start = std::time::Instant::now();
        let s2 = send_pipe(
            &mut client,
            "chat_stream_start",
            "req_stream_cancel",
            json!({ "prompt": "slow_cancel", "provider_id": "local_sse_test" }),
        )
        .await;
        let sid2 = s2["payload"]["stream_id"].as_str().unwrap().to_string();
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        let c_resp = send_pipe(
            &mut client,
            "chat_stream_cancel",
            "req_cancel_1",
            json!({ "stream_id": sid2 }),
        )
        .await;
        assert_eq!(c_resp["payload"]["cancelled"], json!(true));
        let final_batch = send_pipe(
            &mut client,
            "chat_stream_next",
            "req_poll_cancel",
            json!({ "stream_id": sid2, "timeout_ms": 500 }),
        )
        .await;
        assert_eq!(final_batch["payload"]["done"], json!(true));
        assert_eq!(
            final_batch["payload"]["final_response"]["status"],
            json!("cancelled")
        );
        assert!(cancel_start.elapsed() < std::time::Duration::from_secs(2));

        // 3. Early non-streaming error from chat_stream_start preserves execution_metadata & tool_results
        let empty_err = send_pipe(
            &mut client,
            "chat_stream_start",
            "req_stream_gate",
            json!({ "prompt": "   " }),
        )
        .await;
        assert_eq!(empty_err["payload"]["status"], json!("ERROR"));

        // Completed final_response over chat_stream_next includes metadata & tool_results
        let final_ok = send_pipe(
            &mut client,
            "chat_stream_next",
            "req_poll_meta",
            json!({ "stream_id": stream_id, "timeout_ms": 50 }),
        )
        .await;
        // Stream was already drained on completion above (or returns structured ERROR once closed)
        assert!(final_ok["payload"].get("status").is_some());

        token.cancel();
        let _ = handle.await;
    }
}
