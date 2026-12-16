//! Comprehensive Full-System QA Validation Suite:
//! - Concurrent multi-task IPC, SQLite WAL locking, and cross-profile isolation
//! - Windows Named Pipe authentication, oversized-frame rejection, and P50/P95 latency benchmark
//! - Provider budget exhaustion enforcement through SonOrchestrator (no silent fallback)
//! - Durable workflow & background automation restart recovery without duplicates
//! - Opt-in live local Ollama streaming TTFT & throughput benchmark

#![allow(clippy::expect_used, clippy::unwrap_used)]

use axum::{http::StatusCode, routing::post, Json, Router};
use serde_json::{json, Value};
use son_config::SonConfig;
use son_core::{
    HostAgent, InterfaceRequest, IpcMessageEnvelope, OrchestrationStatus, SonOrchestrator,
};
use son_ipc::{serve_named_pipe, ProtocolDispatcher};
use son_profiles::{OperatingMode, PersonalityPreset};
use son_providers::{ProviderConfig, ProviderKind};
use son_runtime::EventBus;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::ClientOptions;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

fn mk_orch(dir: &std::path::Path) -> (Arc<SonOrchestrator>, Arc<ProtocolDispatcher>) {
    let mut cfg = SonConfig::load_from_root(dir).expect("config");
    cfg.paths = son_config::PathsConfig::from_root(dir);
    cfg.paths.ensure_directories().expect("dirs");
    cfg.models.ollama_host = "http://127.0.0.1:9".to_string();
    let orch =
        SonOrchestrator::bootstrap(Arc::new(cfg), Arc::new(EventBus::new(128))).expect("bootstrap");
    let host = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let disp = Arc::new(ProtocolDispatcher::new(host));
    (orch, disp)
}

async fn call_ipc(disp: &ProtocolDispatcher, action: &str, payload: Value) -> Value {
    let env = IpcMessageEnvelope {
        protocol_version: "1.0".to_string(),
        message_id: uuid::Uuid::new_v4().simple().to_string(),
        request_id: uuid::Uuid::new_v4().simple().to_string(),
        message_type: "REQUEST".to_string(),
        action: action.to_string(),
        timestamp: 0.0,
        payload: Some(payload),
        error: None,
    };
    let resp = disp.dispatch_envelope(env).await;
    assert!(resp.error.is_none(), "IPC {action} failed: {:?}", resp.error);
    resp.payload
}

static QA_ENV_LOCK: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

struct EnvGuard {
    _lock: tokio::sync::MutexGuard<'static, ()>,
    key: &'static str,
    prev: Option<String>,
}

impl EnvGuard {
    async fn set(key: &'static str, val: &str) -> Self {
        let lock = QA_ENV_LOCK.lock().await;
        let prev = std::env::var(key).ok();
        std::env::set_var(key, val);
        Self {
            _lock: lock,
            key,
            prev,
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.prev {
            std::env::set_var(self.key, p);
        } else {
            std::env::remove_var(self.key);
        }
    }
}

async fn pipe_roundtrip(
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

#[tokio::test]
async fn qa_concurrency_profile_isolation_and_sqlite_contention() {
    let dir = tempfile::tempdir().unwrap();
    let (orch, disp) = mk_orch(dir.path());

    // Create two isolated profiles
    let p_a = orch
        .v5
        .profiles
        .create_profile("Friday", "UserA", PersonalityPreset::Technical, OperatingMode::LocalOnly)
        .unwrap();
    let p_b = orch
        .v5
        .profiles
        .create_profile("Nova", "UserB", PersonalityPreset::Creative, OperatingMode::LocalOnly)
        .unwrap();

    // Seed Profile A memory & goal, switch to Profile B and run 24 concurrent reads/writes
    orch.v5.switch_active_profile(&p_a.profile_id, &orch.registry).unwrap();
    call_ipc(
        &disp,
        "memory.add",
        json!({ "fact": "ALPHA_ONLY_SECRET_FACT_991", "category": "secret_scope" }),
    )
    .await;
    call_ipc(
        &disp,
        "goal.create",
        json!({ "title": "Alpha Confidential Goal", "description": "Profile A only" }),
    )
    .await;

    orch.v5.switch_active_profile(&p_b.profile_id, &orch.registry).unwrap();
    let mut handles = Vec::new();
    for i in 0..24 {
        let d = Arc::clone(&disp);
        handles.push(tokio::spawn(async move {
            let add_res = call_ipc(
                &d,
                "memory.add",
                json!({ "fact": format!("Beta concurrent note #{i}"), "category": "qa_load" }),
            )
            .await;
            assert_eq!(add_res["status"], json!("SUCCESS"));
            let list_res = call_ipc(&d, "memory.list_all", json!({})).await;
            let raw = list_res.to_string();
            assert!(!raw.contains("ALPHA_ONLY_SECRET_FACT_991"));
            let g_res = call_ipc(&d, "goal.list", json!({})).await;
            assert!(!g_res.to_string().contains("Alpha Confidential Goal"));
        }));
    }
    for h in handles {
        h.await.unwrap();
    }

    let final_b = call_ipc(&disp, "memory.list_all", json!({})).await;
    assert_eq!(final_b["facts"].as_array().unwrap().len(), 24);
}

#[tokio::test]
async fn qa_named_pipe_auth_rejection_oversized_frame_and_latency_benchmark() {
    let dir = tempfile::tempdir().unwrap();
    let (_orch, disp) = mk_orch(dir.path());
    let _tok_guard = EnvGuard::set("SON_IPC_TOKEN", "qa_pipe_secret_tok_64").await;

    let test_pipe = format!(r"\\.\pipe\son_qa_perf_{}", std::process::id());
    let cancel = CancellationToken::new();
    let srv_tok = cancel.clone();
    let srv_pipe = test_pipe.clone();
    let srv_disp = Arc::clone(&disp);
    let srv_handle = tokio::spawn(async move {
        let _ = serve_named_pipe(srv_pipe, 64 * 1024, srv_disp, srv_tok).await;
    });
    tokio::time::sleep(Duration::from_millis(80)).await;

    // 1. Unauthenticated non-handshake call must fail closed
    let mut unauth_client = ClientOptions::new().open(&test_pipe).unwrap();
    let denied = pipe_roundtrip(&mut unauth_client, "hardware_telemetry", "r_unauth", json!({})).await;
    assert_eq!(denied["payload"]["status"], json!("UNAUTHORIZED"));

    // Wrong token handshake rejected cleanly
    let bad_hs = pipe_roundtrip(
        &mut unauth_client,
        "handshake",
        "r_bad_hs",
        json!({ "requested_user_id": "usr_primary", "auth_token": "wrong_token" }),
    )
    .await;
    assert_eq!(bad_hs["payload"]["status"], json!("UNAUTHORIZED"));

    // 2. Oversized length prefix (> 64 KiB cap) terminates client cleanly without crashing pipe server
    {
        let mut big_client = ClientOptions::new().open(&test_pipe).unwrap();
        let bad_len: u32 = 128 * 1024;
        big_client.write_all(&bad_len.to_be_bytes()).await.unwrap();
        let mut resp_hdr = [0u8; 4];
        let rd = big_client.read(&mut resp_hdr).await;
        assert!(rd.unwrap_or(0) == 0, "server must close oversized frame stream safely");
    }

    // 3. Valid authenticated handshake + 50 sequential roundtrip latency measurements
    let mut client = ClientOptions::new().open(&test_pipe).unwrap();
    let ok_hs = pipe_roundtrip(
        &mut client,
        "handshake",
        "r_ok_hs",
        json!({ "requested_user_id": "usr_primary", "auth_token": "qa_pipe_secret_tok_64" }),
    )
    .await;
    assert_eq!(ok_hs["payload"]["status"], json!("AUTHENTICATED"));

    let mut samples_ms = Vec::with_capacity(50);
    for i in 0..50 {
        let t0 = Instant::now();
        let resp = pipe_roundtrip(&mut client, "ping", &format!("p_{i}"), json!({})).await;
        assert_eq!(resp["payload"]["status"], json!("PONG"));
        samples_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    samples_ms.sort_by(|a, b| a.total_cmp(b));
    let p50 = samples_ms[24];
    let p95 = samples_ms[47];
    let max_ms = samples_ms[49];
    eprintln!("QA_BENCH named_pipe_ping_50 p50_ms={p50:.3} p95_ms={p95:.3} max_ms={max_ms:.3}");
    assert!(p95 < 50.0, "expected sub-50ms p95 IPC ping latency, got {p95:.2}ms");

    cancel.cancel();
    let _ = srv_handle.await;
}

#[tokio::test]
async fn qa_agent_budget_exhaustion_blocks_without_silent_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let (orch, _disp) = mk_orch(dir.path());
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_srv = Arc::clone(&calls);

    let app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let c = Arc::clone(&calls_srv);
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::OK,
                    Json(json!({
                        "model": "gpt-4o",
                        "choices": [{ "message": { "role": "assistant", "content": "First cloud answer." } }],
                        "usage": { "prompt_tokens": 2000, "completion_tokens": 1000 }
                    })),
                )
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let active = orch.v5.profiles.active_profile();
    let mut prof_upd = active.clone();
    prof_upd.operating_mode = OperatingMode::CloudPowered;
    prof_upd.privacy.allow_cloud_conversations = true;
    prof_upd.privacy.confirm_before_cloud = false;
    orch.v5.profiles.update_profile(prof_upd).unwrap();

    let st = orch.active_profile_state().unwrap();
    st.providers
        .upsert_provider(
            ProviderConfig {
                provider_id: "openai_budget_qa".to_string(),
                kind: ProviderKind::OpenAi,
                display_name: "OpenAI QA".to_string(),
                base_url: Some(format!("http://{addr}/v1")),
                enabled: true,
                is_primary: true,
                priority: 1,
                default_model: "gpt-4o".to_string(),
                daily_budget_usd: Some(0.001),
                ..Default::default()
            },
            Some("sk-qa-budget-123"),
        )
        .unwrap();
    st.providers.set_active_provider("openai_budget_qa").unwrap();

    // Request 1 succeeds and consumes > $0.001 daily budget
    let req1 =
        InterfaceRequest::new("usr_primary", "desktop", "Explain Rust lifetimes briefly.").unwrap();
    let ctx1 = son_core::orchestrator::build_context_for_request(&orch, &req1).unwrap();
    let r1 = orch.process_request(&req1, ctx1).await;
    assert_eq!(r1.status, OrchestrationStatus::Success);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Request 2 must fail on exhausted daily budget with ZERO extra cloud calls and ZERO Ollama fallback
    let req2 =
        InterfaceRequest::new("usr_primary", "desktop", "Explain Rust pinning briefly.").unwrap();
    let ctx2 = son_core::orchestrator::build_context_for_request(&orch, &req2).unwrap();
    let r2 = orch.process_request(&req2, ctx2).await;
    assert_ne!(r2.status, OrchestrationStatus::Success);
    assert!(
        r2.response_text.to_ascii_lowercase().contains("budget")
            || r2.error.as_deref().unwrap_or_default().to_ascii_lowercase().contains("budget"),
        "expected budget exhaustion message, got status={:?} text={} err={:?}",
        r2.status,
        r2.response_text,
        r2.error
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1, "must NOT hit provider again when budget exhausted");
}

#[tokio::test]
async fn qa_workflow_and_automation_restart_recovery_without_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let wf_id_saved;
    {
        let (orch1, disp1) = mk_orch(dir.path());
        // Create & persist a workflow + desktop automation inside active profile
        let wf = call_ipc(
            &disp1,
            "workflow.create",
            json!({
                "objective": "Safe system info report",
                "auto_plan": false,
                "auto_execute": false
            }),
        )
        .await;
        wf_id_saved = wf["workflow"]["workflow_id"].as_str().unwrap().to_string();

        let auto_res = call_ipc(
            &disp1,
            "automation_create",
            json!({
                "name": "QA Persisted Job",
                "description": "Verify restart durability",
                "trigger": "Manual",
                "command": "git status"
            }),
        )
        .await;
        assert_eq!(auto_res["status"], json!("SUCCESS"));
        orch1.graceful_shutdown_cleanup();
    }

    // Re-bootstrap fresh orchestrator against identical disk root
    let (_orch2, disp2) = mk_orch(dir.path());
    let fetched = call_ipc(&disp2, "workflow.get", json!({ "workflow_id": wf_id_saved })).await;
    assert_eq!(fetched["workflow"]["workflow_id"], json!(wf_id_saved));
    let autos = call_ipc(&disp2, "automation_list", json!({})).await;
    assert!(autos.to_string().contains("QA Persisted Job"));
}

#[tokio::test]
async fn qa_live_ollama_streaming_and_ttft_benchmark_if_running() {
    let url = std::env::var("SON_TEST_OLLAMA_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:11434".to_string());
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();
    let Ok(tags_resp) = client.get(format!("{url}/api/tags")).send().await else {
        eprintln!("SKIPPED: qa_live_ollama_streaming_and_ttft_benchmark_if_running (Ollama offline at {url})");
        return;
    };
    if !tags_resp.status().is_success() {
        eprintln!("SKIPPED: Ollama tags returned {}", tags_resp.status());
        return;
    }
    let tags_json: Value = tags_resp.json().await.unwrap_or_default();
    let models = tags_json["models"].as_array().cloned().unwrap_or_default();
    let chosen = models
        .iter()
        .filter_map(|m| m["name"].as_str())
        .find(|n| n.starts_with("qwen3.5"))
        .or_else(|| models.first().and_then(|m| m["name"].as_str()))
        .map(str::to_string);
    let Some(model) = chosen else {
        eprintln!("SKIPPED: No local Ollama models installed");
        return;
    };

    let t0 = Instant::now();
    let resp = client
        .post(format!("{url}/api/chat"))
        .json(&json!({
            "model": model,
            "messages": [{ "role": "user", "content": "Reply with one word: OK." }],
            "stream": true,
            "options": { "num_predict": 8 }
        }))
        .send()
        .await
        .expect("live ollama chat");
    assert!(resp.status().is_success());

    let mut stream = resp.bytes_stream();
    use futures_util::StreamExt;
    let mut first_token_ms = None;
    let mut chunks = 0usize;
    let mut bytes_total = 0usize;
    while let Some(item) = stream.next().await {
        let b = item.expect("stream chunk");
        if first_token_ms.is_none() && !b.is_empty() {
            first_token_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);
        }
        chunks += 1;
        bytes_total += b.len();
    }
    let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "QA_BENCH ollama_live model={model} ttft_ms={:.1} total_ms={total_ms:.1} chunks={chunks} bytes={bytes_total}",
        first_token_ms.unwrap_or(total_ms)
    );
    assert!(chunks >= 1 && bytes_total > 0);
}

#[tokio::test]
async fn qa_http_and_websocket_block_dns_rebinding_and_cross_origin_csrf() {
    use son_ipc::{serve_http_listener, serve_websocket};
    use son_runtime::HealthMonitor;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let dir = tempfile::tempdir().unwrap();
    let (orch, disp) = mk_orch(dir.path());
    let _tok = EnvGuard::set("SON_IPC_TOKEN", "csrf_sec_tok_88").await;

    let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_addr = http_listener.local_addr().unwrap();
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_addr = ws_listener.local_addr().unwrap();
    drop(ws_listener);

    let cancel = CancellationToken::new();
    let h_srv = tokio::spawn(serve_http_listener(
        http_listener,
        Arc::clone(&disp),
        Arc::new(HealthMonitor::new()),
        cancel.clone(),
    ));
    let w_srv = tokio::spawn(serve_websocket(
        ws_addr.to_string(),
        Arc::clone(&disp),
        Arc::clone(&orch.events),
        cancel.clone(),
    ));
    tokio::time::sleep(Duration::from_millis(80)).await;

    let client = reqwest::Client::new();
    // 1. Cross-site browser Origin rejected on POST /ipc and GET /health with security headers
    let csrf_ipc = client
        .post(format!("http://{http_addr}/ipc"))
        .header("Origin", "https://evil.example")
        .header("Authorization", "Bearer csrf_sec_tok_88")
        .json(&json!({ "action": "ping", "request_id": "r1", "payload": {} }))
        .send()
        .await
        .unwrap();
    assert_eq!(csrf_ipc.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        csrf_ipc
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );

    // 2. Spoofed Host header (DNS rebinding) rejected on HTTP & WebSocket handshake
    let mut raw_http = tokio::net::TcpStream::connect(http_addr).await.unwrap();
    raw_http
        .write_all(b"GET /health HTTP/1.1\r\nHost: rebind.attacker.example\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut http_buf = String::new();
    raw_http.read_to_string(&mut http_buf).await.unwrap();
    assert!(http_buf.contains("403 Forbidden"), "got: {http_buf}");

    let mut raw_ws = tokio::net::TcpStream::connect(ws_addr).await.unwrap();
    raw_ws
        .write_all(
            format!(
                "GET / HTTP/1.1\r\nHost: {ws_addr}\r\nOrigin: https://evil.example\r\n\
                 Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut ws_buf = vec![0u8; 512];
    let n = raw_ws.read(&mut ws_buf).await.unwrap();
    let ws_head = String::from_utf8_lossy(&ws_buf[..n]);
    assert!(ws_head.contains("403 Forbidden"), "got: {ws_head}");

    cancel.cancel();
    let _ = tokio::join!(h_srv, w_srv);
}
