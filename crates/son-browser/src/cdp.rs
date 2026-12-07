//! Chrome DevTools Protocol (CDP) JSON-RPC/WebSocket transport and pre-connect network guard.
//!
//! # Role in SON
//! Low-level transport used by `BrowserManager` to talk to Chromium's browser and page targets
//! over loopback HTTP (`/json/version`, `/json/list`) and WebSocket JSON-RPC.
//!
//! # Data Flow
//! - Outbound `send` calls assign an atomic `id`, register a `oneshot` waiter in `pending`, and
//!   enqueue the JSON payload onto an unbounded MPSC channel drained by a dedicated writer task.
//! - The reader task demultiplexes incoming WebSocket frames: replies with an `id` resolve their
//!   matching `pending` waiter, while `Fetch.requestPaused` events are dispatched to
//!   `handle_paused_document_request` for live SSRF/redirect filtering before the browser sends
//!   the HTTP request.
//!
//! # Concurrency & Security Invariants
//! - `Fetch.requestPaused` checks run in spawned Tokio tasks so blocking DNS lookups never stall
//!   the WebSocket reader loop.
//! - When a paused document navigation violates `BrowserNetworkPolicy`, it is failed immediately
//!   with `Fetch.failRequest` (`AccessDenied`) and recorded in `last_blocked_navigation` so
//!   `BrowserManager::navigate` can surface `BrowserError::RedirectBlocked`.
//! - On WebSocket disconnect, all outstanding `pending` waiters are failed promptly to avoid hangs.

use crate::error::BrowserError;
use crate::policy::BrowserNetworkPolicy;
use dashmap::DashMap;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_security::SecurityAuditLogger;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

// Shared HTTP client for loopback DevTools discovery endpoints (`/json/version`, `/json/list`).
static CDP_HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .tcp_nodelay(true)
        .pool_max_idle_per_host(4)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

/// Target descriptor returned by Chromium's `/json/list` DevTools HTTP endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CdpTargetInfo {
    pub id: String,
    #[serde(rename = "type")]
    pub target_type: String,
    pub title: String,
    pub url: String,
    #[serde(rename = "webSocketDebuggerUrl", default)]
    pub ws_url: Option<String>,
}

/// Async Chrome DevTools Protocol WebSocket client multiplexing commands/responses
/// and optional pre-connect `Fetch.requestPaused` network enforcement.
pub struct CdpConnection {
    outbound_tx: mpsc::UnboundedSender<String>,
    pending: Arc<DashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    next_id: Arc<AtomicU64>,
    last_blocked_navigation: Arc<Mutex<Option<(String, String)>>>,
    expected_nav_origin: Arc<Mutex<Option<String>>>,
    _reader_handle: tokio::task::JoinHandle<()>,
    _writer_handle: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for CdpConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CdpConnection")
            .field("pending_count", &self.pending.len())
            .finish()
    }
}

impl CdpConnection {
    /// Connect to a CDP WebSocket without document-request interception (used for browser-level target control).
    pub async fn connect(ws_url: &str) -> Result<Self, BrowserError> {
        Self::connect_with_guard(ws_url, None).await
    }

    /// Connect to a CDP WebSocket, optionally enforcing `BrowserNetworkPolicy` on `Fetch.requestPaused` events.
    pub async fn connect_with_guard(
        ws_url: &str,
        guard: Option<(BrowserNetworkPolicy, Arc<SecurityAuditLogger>)>,
    ) -> Result<Self, BrowserError> {
        let (ws_stream, _) = tokio_tungstenite::connect_async(ws_url)
            .await
            .map_err(|e| BrowserError::CdpError(format!("WebSocket connect failed: {e}")))?;

        let (mut write, mut read) = ws_stream.split();
        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<String>();
        let pending: Arc<DashMap<u64, oneshot::Sender<Result<Value, String>>>> =
            Arc::new(DashMap::new());
        let next_id = Arc::new(AtomicU64::new(1));
        let last_blocked_navigation: Arc<Mutex<Option<(String, String)>>> =
            Arc::new(Mutex::new(None));
        let expected_nav_origin: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        // Dedicated writer task serializes all outbound JSON-RPC frames and Fetch continuations.
        let writer_handle = tokio::spawn(async move {
            while let Some(msg) = outbound_rx.recv().await {
                if write.send(Message::Text(msg.into())).await.is_err() {
                    break;
                }
            }
        });

        let pending_reader = Arc::clone(&pending);
        let outbound_events = outbound_tx.clone();
        let next_id_events = Arc::clone(&next_id);
        let blocked_events = Arc::clone(&last_blocked_navigation);
        let origin_events = Arc::clone(&expected_nav_origin);

        // Reader task routes command responses by `id` and dispatches `Fetch.requestPaused` guard checks.
        let reader_handle = tokio::spawn(async move {
            while let Some(item) = read.next().await {
                let Ok(msg) = item else {
                    break;
                };
                if let Message::Text(txt) = msg {
                    if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                        if let Some(id) = val.get("id").and_then(|v| v.as_u64()) {
                            if let Some((_, tx)) = pending_reader.remove(&id) {
                                if let Some(err) = val.get("error") {
                                    let msg = err
                                        .get("message")
                                        .and_then(|m| m.as_str())
                                        .unwrap_or("Unknown CDP error")
                                        .to_string();
                                    let _ = tx.send(Err(msg));
                                } else {
                                    let result = val.get("result").cloned().unwrap_or(Value::Null);
                                    let _ = tx.send(Ok(result));
                                }
                            }
                        } else if val.get("method").and_then(|m| m.as_str())
                            == Some("Fetch.requestPaused")
                        {
                            if let Some((ref pol, ref audit)) = guard {
                                let params = val.get("params").cloned().unwrap_or(Value::Null);
                                let pol = pol.clone();
                                let audit = Arc::clone(audit);
                                let tx = outbound_events.clone();
                                let id_gen = Arc::clone(&next_id_events);
                                let blocked = Arc::clone(&blocked_events);
                                let orig = origin_events.lock().clone();
                                // Offload validation so synchronous DNS resolution cannot block the reader loop.
                                tokio::spawn(async move {
                                    handle_paused_document_request(
                                        &params, &pol, &audit, &tx, &id_gen, &blocked, orig,
                                    );
                                });
                            }
                        }
                    }
                }
            }
            // Fail any remaining waiters on disconnect
            let keys: Vec<u64> = pending_reader.iter().map(|e| *e.key()).collect();
            for k in keys {
                if let Some((_, tx)) = pending_reader.remove(&k) {
                    let _ = tx.send(Err("CDP WebSocket disconnected".to_string()));
                }
            }
        });

        Ok(Self {
            outbound_tx,
            pending,
            next_id,
            last_blocked_navigation,
            expected_nav_origin,
            _reader_handle: reader_handle,
            _writer_handle: writer_handle,
        })
    }

    /// Clear any previous block notice and record the expected starting URL before `Page.navigate`.
    pub fn prepare_navigation(&self, initial_url: Option<&str>) {
        *self.last_blocked_navigation.lock() = None;
        *self.expected_nav_origin.lock() = initial_url.map(ToOwned::to_owned);
    }

    /// Consume the `(blocked_url, reason)` recorded by the Fetch interceptor, if any.
    pub fn take_blocked_navigation(&self) -> Option<(String, String)> {
        self.last_blocked_navigation.lock().take()
    }

    /// Send a CDP method call and await its response up to `timeout`, cleaning up `pending` on timeout.
    pub async fn send(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, BrowserError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.insert(id, tx);

        let cmd = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        let raw = serde_json::to_string(&cmd)
            .map_err(|e| BrowserError::CdpError(format!("Serialize failed: {e}")))?;

        if self.outbound_tx.send(raw).is_err() {
            self.pending.remove(&id);
            return Err(BrowserError::CdpError(
                "CDP writer channel closed".to_string(),
            ));
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(val))) => Ok(val),
            Ok(Ok(Err(e))) => Err(BrowserError::CdpError(e)),
            Ok(Err(_)) => Err(BrowserError::CdpError(
                "CDP response channel dropped".into(),
            )),
            Err(_) => {
                self.pending.remove(&id);
                Err(BrowserError::Timeout(
                    format!("cdp:{method}"),
                    timeout.as_secs_f64(),
                ))
            }
        }
    }
}

/// Discover browser-level WebSocket URL from loopback `/json/version`.
pub async fn fetch_browser_ws_url(debug_port: u16) -> Result<String, BrowserError> {
    let url = format!("http://127.0.0.1:{debug_port}/json/version");
    let resp =
        CDP_HTTP_CLIENT.get(&url).send().await.map_err(|e| {
            BrowserError::CdpError(format!("CDP version endpoint unreachable: {e}"))
        })?;
    let val: Value = resp
        .json()
        .await
        .map_err(|e| BrowserError::CdpError(e.to_string()))?;
    val.get("webSocketDebuggerUrl")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
        .ok_or_else(|| BrowserError::CdpError("Missing webSocketDebuggerUrl".to_string()))
}

/// List open page/tab targets from loopback `/json/list`.
pub async fn fetch_page_targets(debug_port: u16) -> Result<Vec<CdpTargetInfo>, BrowserError> {
    let url = format!("http://127.0.0.1:{debug_port}/json/list");
    let resp = CDP_HTTP_CLIENT
        .get(&url)
        .send()
        .await
        .map_err(|e| BrowserError::CdpError(e.to_string()))?;
    let targets: Vec<CdpTargetInfo> = resp
        .json()
        .await
        .map_err(|e| BrowserError::CdpError(e.to_string()))?;
    Ok(targets
        .into_iter()
        .filter(|t| t.target_type == "page")
        .collect())
}

// Evaluate a paused `Document` request against `BrowserNetworkPolicy` and either continue or fail it.
fn handle_paused_document_request(
    params: &Value,
    policy: &BrowserNetworkPolicy,
    audit: &SecurityAuditLogger,
    outbound_tx: &mpsc::UnboundedSender<String>,
    id_gen: &AtomicU64,
    blocked_slot: &Mutex<Option<(String, String)>>,
    expected_origin: Option<String>,
) {
    let Some(req_id) = params.get("requestId").and_then(|v| v.as_str()) else {
        return;
    };
    let req_url = params
        .pointer("/request/url")
        .and_then(|v| v.as_str())
        .unwrap_or_default();

    // Allow blank tab resets; validate all other document requests (and redirects from expected_origin).
    let allowed = if req_url == "about:blank" {
        Ok(())
    } else if let Some(ref orig) = expected_origin {
        policy
            .validate_redirect(orig, req_url, false, true, Some(audit))
            .map(|_| ())
    } else {
        policy
            .validate_navigation_url(req_url, true, Some(audit))
            .map(|_| ())
    };

    let cmd = match allowed {
        Ok(()) => json!({
            "id": id_gen.fetch_add(1, Ordering::Relaxed),
            "method": "Fetch.continueRequest",
            "params": { "requestId": req_id }
        }),
        Err(err) => {
            *blocked_slot.lock() = Some((req_url.to_string(), err.to_string()));
            json!({
                "id": id_gen.fetch_add(1, Ordering::Relaxed),
                "method": "Fetch.failRequest",
                "params": { "requestId": req_id, "errorReason": "AccessDenied" }
            })
        }
    };
    if let Ok(raw) = serde_json::to_string(&cmd) {
        let _ = outbound_tx.send(raw);
    }
}
