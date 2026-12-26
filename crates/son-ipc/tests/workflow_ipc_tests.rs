#![allow(clippy::expect_used, clippy::unwrap_used)]

use axum::http::StatusCode;
use serde_json::{json, Value};
use son_config::SonConfig;
use son_core::{HostAgent, IpcMessageEnvelope, IpcResponseEnvelope, SonOrchestrator};
use son_ipc::{serve_http_listener, serve_named_pipe, ProtocolDispatcher};
use son_runtime::{EventBus, HealthMonitor};
use std::sync::Arc;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::ClientOptions;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

static IPC_ENV_LOCK: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

struct EnvVarGuard {
    _lock: tokio::sync::MutexGuard<'static, ()>,
    key: &'static str,
    prev: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    async fn set(key: &'static str, val: &str) -> Self {
        let lock = IPC_ENV_LOCK.lock().await;
        let prev = std::env::var_os(key);
        std::env::set_var(key, val);
        Self {
            _lock: lock,
            key,
            prev,
        }
    }

    async fn unset(key: &'static str) -> Self {
        let lock = IPC_ENV_LOCK.lock().await;
        let prev = std::env::var_os(key);
        std::env::remove_var(key);
        Self {
            _lock: lock,
            key,
            prev,
        }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}

fn test_config(root: &std::path::Path) -> Arc<SonConfig> {
    let mut cfg = SonConfig::load_from_root(root)
        .unwrap_or_else(|_| SonConfig::load().expect("fallback config"));
    cfg.paths = son_config::PathsConfig::from_root(root);
    let _ = cfg.paths.ensure_directories();
    cfg.models.ollama_host = "http://127.0.0.1:1".to_string();
    Arc::new(cfg)
}

async fn send_pipe_frame(
    client: &mut tokio::net::windows::named_pipe::NamedPipeClient,
    action: &str,
    payload: Value,
) -> IpcResponseEnvelope {
    let env = IpcMessageEnvelope {
        protocol_version: "1.0".to_string(),
        message_id: format!("m_{action}"),
        request_id: format!("r_{action}"),
        message_type: "REQUEST".to_string(),
        action: action.to_string(),
        timestamp: 0.0,
        payload: Some(payload),
        error: None,
    };
    let bytes = serde_json::to_vec(&env).unwrap();
    let len = (bytes.len() as u32).to_be_bytes();
    client.write_all(&len).await.unwrap();
    client.write_all(&bytes).await.unwrap();
    client.flush().await.unwrap();

    let mut hdr = [0u8; 4];
    client.read_exact(&mut hdr).await.unwrap();
    let rlen = u32::from_be_bytes(hdr) as usize;
    let mut buf = vec![0u8; rlen];
    client.read_exact(&mut buf).await.unwrap();
    serde_json::from_slice(&buf).unwrap()
}

/// Scenario 22: Verify that denied and unauthenticated workflow operations do NOT execute.
#[tokio::test]
async fn scenario_22_unauthenticated_http_and_unauthorized_actor_rejected() {
    let dir = TempDir::new().expect("tempdir");
    let cfg = test_config(dir.path());
    let events = Arc::new(EventBus::new(32));
    let orch = SonOrchestrator::bootstrap(cfg, events).expect("orch");
    let agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let dispatcher = Arc::new(ProtocolDispatcher::new(agent));
    let health = Arc::new(HealthMonitor::default());

    let _ipc_token_guard = EnvVarGuard::set("SON_IPC_TOKEN", "v4_test_secret_token_999").await;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let cancel = CancellationToken::new();
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        let _ = serve_http_listener(listener, dispatcher, health, cancel_bg).await;
    });

    let client = reqwest::Client::new();
    let env = IpcMessageEnvelope {
        protocol_version: "1.0".to_string(),
        message_id: "m1".to_string(),
        request_id: "r1".to_string(),
        message_type: "REQUEST".to_string(),
        action: "workflow.create".to_string(),
        timestamp: 0.0,
        payload: Some(json!({ "objective": "Unauthenticated attempt" })),
        error: None,
    };

    let unauth_resp = client
        .post(format!("http://{addr}/ipc"))
        .json(&env)
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);

    // Authenticated HTTP request with unauthorized actor (`guest_user`) must still be rejected!
    let bad_actor_env = IpcMessageEnvelope {
        protocol_version: "1.0".to_string(),
        message_id: "m2".to_string(),
        request_id: "r2".to_string(),
        message_type: "REQUEST".to_string(),
        action: "workflow.create".to_string(),
        timestamp: 0.0,
        payload: Some(json!({ "objective": "Guest attempt", "user_id": "guest_user" })),
        error: None,
    };
    let bad_actor_resp: IpcResponseEnvelope = client
        .post(format!("http://{addr}/ipc"))
        .header("X-Son-Token", "v4_test_secret_token_999")
        .json(&bad_actor_env)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(bad_actor_resp.error.is_some());

    cancel.cancel();
    drop(_ipc_token_guard);
}

/// Scenario 19 + Full Harmless Real-Tool Demonstration over Named Pipe IPC:
/// 1) Inspect system (`get_system_info`),
/// 2) Read harmless sample file (`read_file`),
/// 3) Write summary into designated test folder (`create_file`, verified with `FileExists`),
/// 4) Drop the Named Pipe client abruptly, reconnect, and verify persisted workflow + events!
#[tokio::test]
async fn scenario_19_and_harmless_e2e_demo_over_named_pipe_ipc() {
    let _ipc_token_guard = EnvVarGuard::unset("SON_IPC_TOKEN").await;
    let dir = TempDir::new().expect("tempdir");
    let demo_dir = dir.path().join("workflow_demo");
    std::fs::create_dir_all(&demo_dir).unwrap();
    let sample_in = demo_dir.join("sample_input.txt");
    let summary_out = demo_dir.join("demo_summary.txt");
    std::fs::write(
        &sample_in,
        "SON V4 Workflow Engine synthetic sample telemetry note.",
    )
    .unwrap();

    let cfg = test_config(dir.path());
    let events = Arc::new(EventBus::new(64));
    let orch = SonOrchestrator::bootstrap(cfg, events).expect("orch");
    let agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let dispatcher = Arc::new(ProtocolDispatcher::new(agent));

    let pipe_name = format!(r"\\.\pipe\son_v4_test_{}", uuid::Uuid::new_v4().simple());
    let cancel = CancellationToken::new();
    let cancel_bg = cancel.clone();
    let pipe_clone = pipe_name.clone();
    tokio::spawn(async move {
        let _ = serve_named_pipe(pipe_clone, 10 * 1024 * 1024, dispatcher, cancel_bg).await;
    });

    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let mut client1 = ClientOptions::new().open(&pipe_name).expect("connect pipe");

    let hs = send_pipe_frame(
        &mut client1,
        "handshake",
        json!({ "requested_user_id": "usr_primary", "client_type": "wpf_desktop" }),
    )
    .await;
    assert_eq!(hs.payload["status"], "AUTHENTICATED");
    let session_id = hs.payload["session_id"].as_str().unwrap().to_string();

    let created = send_pipe_frame(
        &mut client1,
        "workflow.create",
        json!({
            "schema_version": "1.0",
            "objective": "Harmless local inspect, file read, summarize & write demo",
            "user_id": "usr_primary",
            "session_id": session_id
        }),
    )
    .await;
    assert_eq!(created.error, None);
    let wf_id = created.payload["workflow"]["workflow_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Note: SafeFilesystem checks workspace/user folders cleanly since `TempDir` is under user profile (`AppData\Local\Temp`)!
    let demo_plan = json!({
        "schema_version": "1.0",
        "planner_model": "harmless_demo",
        "summary": "Inspect host, read synthetic note, save local summary in test directory",
        "steps": [
            {
                "step_id": "step_inspect",
                "title": "Inspect host config",
                "description": "Read host CPU, RAM, and GPU snapshot",
                "tool_name": "get_system_info",
                "arguments": {},
                "dependencies": [],
                "expected_result": "Hardware snapshot",
                "completion_condition": { "type": "non_empty_output" }
            },
            {
                "step_id": "step_read",
                "title": "Read sample input file",
                "description": "Read synthetic sample input text",
                "tool_name": "read_file",
                "arguments": { "path": sample_in.to_string_lossy() },
                "dependencies": [],
                "expected_result": "Sample input text",
                "completion_condition": { "type": "output_contains", "text": "synthetic sample" }
            },
            {
                "step_id": "step_write",
                "title": "Save local summary",
                "description": "Save summary into designated TempDir test folder",
                "tool_name": "create_file",
                "arguments": {
                    "path": summary_out.to_string_lossy(),
                    "content": "SON V4 Demo Summary: inspected local host and verified sample input cleanly.",
                    "overwrite": true
                },
                "dependencies": ["step_inspect", "step_read"],
                "expected_result": "Summary report created on disk",
                "completion_condition": { "type": "file_exists", "path_arg": "path" }
            }
        ]
    });

    let planned = send_pipe_frame(
        &mut client1,
        "workflow.plan",
        json!({
            "schema_version": "1.0",
            "workflow_id": wf_id,
            "plan": demo_plan,
            "auto_execute": true,
            "wait": true
        }),
    )
    .await;
    assert_eq!(planned.error, None);
    assert_eq!(planned.payload["workflow"]["state"], "Completed");
    assert!(
        summary_out.is_file(),
        "Expected summary file to exist on disk"
    );

    // Scenario 19: Drop client1 cleanly ("disconnected WPF client"), open fresh client2, verify persisted history!
    drop(client1);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let mut client2 = ClientOptions::new()
        .open(&pipe_name)
        .expect("reconnect pipe");
    let hs2 = send_pipe_frame(
        &mut client2,
        "handshake",
        json!({ "requested_user_id": "usr_primary", "client_type": "wpf_desktop" }),
    )
    .await;
    assert_eq!(hs2.payload["status"], "AUTHENTICATED");

    let list_resp = send_pipe_frame(&mut client2, "workflow.list", json!({})).await;
    assert_eq!(list_resp.payload["count"], 1);

    let events_resp = send_pipe_frame(
        &mut client2,
        "workflow.get_events",
        json!({ "workflow_id": wf_id }),
    )
    .await;
    assert!(events_resp.payload["count"].as_u64().unwrap_or(0) >= 6);

    cancel.cancel();
}

#[tokio::test]
async fn computer_use_ipc_auth_and_named_pipe_roundtrip() {
    let dir = TempDir::new().expect("tempdir");
    let cfg = test_config(dir.path());
    let events = Arc::new(EventBus::new(64));
    let orch = SonOrchestrator::bootstrap(cfg, events).expect("orch");
    let agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let dispatcher = Arc::new(ProtocolDispatcher::new(agent));
    let health = Arc::new(HealthMonitor::default());

    let _ipc_token_guard = EnvVarGuard::set("SON_IPC_TOKEN", "v41_ipc_secret_token").await;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let cancel_http = CancellationToken::new();
    let cancel_http_bg = cancel_http.clone();
    let disp_http = Arc::clone(&dispatcher);
    tokio::spawn(async move {
        let _ = serve_http_listener(listener, disp_http, health, cancel_http_bg).await;
    });

    let http = reqwest::Client::new();
    let env = IpcMessageEnvelope {
        protocol_version: "1.0".to_string(),
        message_id: "cu1".to_string(),
        request_id: "cu_r1".to_string(),
        message_type: "REQUEST".to_string(),
        action: "browser.create_session".to_string(),
        timestamp: 0.0,
        payload: Some(json!({ "headless": true })),
        error: None,
    };
    let unauth = http
        .post(format!("http://{addr}/ipc"))
        .json(&env)
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let guest_env = IpcMessageEnvelope {
        protocol_version: "1.0".to_string(),
        message_id: "cu2".to_string(),
        request_id: "cu_r2".to_string(),
        message_type: "REQUEST".to_string(),
        action: "computer.get_status".to_string(),
        timestamp: 0.0,
        payload: Some(json!({ "actor": "guest_user" })),
        error: None,
    };
    let guest_resp: IpcResponseEnvelope = http
        .post(format!("http://{addr}/ipc"))
        .header("X-Son-Token", "v41_ipc_secret_token")
        .json(&guest_env)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(guest_resp.error.is_some());

    cancel_http.cancel();

    let pipe_name = format!(r"\\.\pipe\son_cu_test_{}", uuid::Uuid::new_v4().simple());
    let cancel_pipe = CancellationToken::new();
    let cancel_pipe_bg = cancel_pipe.clone();
    let pipe_srv_name = pipe_name.clone();
    let disp_pipe = Arc::clone(&dispatcher);
    tokio::spawn(async move {
        let _ = serve_named_pipe(pipe_srv_name, 1024 * 1024, disp_pipe, cancel_pipe_bg).await;
    });
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;

    let mut pipe = ClientOptions::new().open(&pipe_name).expect("open pipe");
    let hs = send_pipe_frame(
        &mut pipe,
        "handshake",
        json!({
            "requested_user_id": "usr_primary",
            "client_type": "wpf_desktop",
            "auth_token": "v41_ipc_secret_token"
        }),
    )
    .await;
    assert_eq!(hs.payload["status"], "AUTHENTICATED");

    let caps = send_pipe_frame(&mut pipe, "computer.get_capabilities", json!({})).await;
    assert_eq!(caps.payload["status"], "SUCCESS");
    assert!(caps.payload["adapters"].as_array().is_some());

    let status = send_pipe_frame(&mut pipe, "computer.get_status", json!({})).await;
    assert_eq!(status.payload["status"], "SUCCESS");
    assert!(status.payload["windows"].as_array().is_some());

    if !orch.browser.installed_browsers().is_empty() {
        let created = send_pipe_frame(
            &mut pipe,
            "browser.create_session",
            json!({ "headless": true }),
        )
        .await;
        assert_eq!(created.error, None);
        let sid = created.payload["session"]["session_id"]
            .as_str()
            .unwrap()
            .to_string();

        let tabs =
            send_pipe_frame(&mut pipe, "browser.list_tabs", json!({ "session_id": sid })).await;
        assert_eq!(tabs.payload["status"], "SUCCESS");

        let insp = send_pipe_frame(
            &mut pipe,
            "browser.inspect_tab",
            json!({ "session_id": sid, "max_text_chars": 1000 }),
        )
        .await;
        assert_eq!(insp.payload["status"], "SUCCESS");
        assert!(insp.payload["observation"]["url"].is_string());

        let closed = send_pipe_frame(
            &mut pipe,
            "browser.close_session",
            json!({ "session_id": sid, "clear_profile_data": true }),
        )
        .await;
        assert_eq!(closed.payload["closed"], true);
        assert!(orch.browser.list_sessions().is_empty());
    }

    drop(_ipc_token_guard);
    cancel_pipe.cancel();
}

#[tokio::test]
async fn model_routing_and_strict_ollama_model_set_validation() {
    use axum::{routing::get, Json, Router};
    use son_providers::TaskRole;

    let app = Router::new().route(
        "/api/tags",
        get(|| async {
            Json(json!({
                "models": [
                    { "name": "qwen3.5:4b" },
                    { "name": "mimo-v2.6:latest" },
                    { "name": "Qwen3:8b" },
                    { "name": "qwen3-vl:8b" },
                    { "name": "nomic-embed-text:latest" }
                ]
            }))
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let mut cfg = SonConfig::load_from_root(dir.path()).unwrap();
    cfg.paths = son_config::PathsConfig::from_root(dir.path());
    let _ = cfg.paths.ensure_directories();
    cfg.models.ollama_host = format!("http://{mock_addr}");
    assert_eq!(cfg.models.main_model, "qwen3.5:4b");
    assert_eq!(cfg.models.coding_model, "mimo-v2.6");
    assert_eq!(cfg.models.planner_model, "Qwen3:8b");
    assert_eq!(cfg.models.vision_model, "qwen3-vl:8b");
    assert_eq!(cfg.models.embed_model, "nomic-embed-text:latest");
    assert_eq!(cfg.models.context_window, 4096);

    let orch = SonOrchestrator::bootstrap(Arc::new(cfg.clone()), Arc::new(EventBus::new(64))).unwrap();
    let state = orch.active_profile_state().unwrap();
    let ollama_cfg = state
        .providers
        .get_provider_config("ollama_local")
        .expect("ollama_local exists");
    assert_eq!(ollama_cfg.default_model, "qwen3.5:4b");
    assert_eq!(
        ollama_cfg.task_models.get(&TaskRole::Coding).map(String::as_str),
        Some("mimo-v2.6")
    );
    assert_eq!(
        ollama_cfg.task_models.get(&TaskRole::Planning).map(String::as_str),
        Some("Qwen3:8b")
    );
    assert_eq!(
        ollama_cfg.task_models.get(&TaskRole::Vision).map(String::as_str),
        Some("qwen3-vl:8b")
    );
    assert_eq!(
        ollama_cfg.task_models.get(&TaskRole::Embedding).map(String::as_str),
        Some("nomic-embed-text:latest")
    );

    let planner_model = orch
        .workflow
        .planner
        .select_local_model(&orch.ollama, &orch.gpu, None)
        .await
        .unwrap();
    assert_eq!(planner_model, "Qwen3:8b");

    let cap = orch.model_manager.probe_capability(&orch.config.models).await;
    assert!(cap.liveness_reachable);
    assert!(cap.main_model_ready);
    assert!(cap.coding_model_ready);
    assert!(cap.planner_model_ready);
    assert!(cap.vision_model_ready);
    assert!(cap.embed_model_ready);

    let agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let disp = ProtocolDispatcher::new(agent);
    let env = |action: &str, payload: Value| -> IpcMessageEnvelope {
        serde_json::from_value(json!({ "action": action, "payload": payload })).unwrap()
    };

    let listed = disp.dispatch_envelope(env("model_list", json!({}))).await;
    assert_eq!(listed.payload["status"], "SUCCESS");
    assert_eq!(listed.payload["role_defaults"]["main"], "qwen3.5:4b");
    assert_eq!(listed.payload["role_defaults"]["coding"], "mimo-v2.6");
    assert_eq!(listed.payload["role_defaults"]["planner"], "Qwen3:8b");

    // Valid switch including implicit `:latest` matching (`mimo-v2.6` matches `mimo-v2.6:latest`)
    let ok_sw = disp
        .dispatch_envelope(env("model_set", json!({ "model": "mimo-v2.6" })))
        .await;
    assert_eq!(ok_sw.payload["status"], "SUCCESS");
    assert_eq!(ok_sw.payload["active_model"], "mimo-v2.6");

    // Fake/uninstalled models must be rejected explicitly when Ollama is reachable
    let bad_sw = disp
        .dispatch_envelope(env("model_set", json!({ "model": "fake-missing-model:7b" })))
        .await;
    assert!(bad_sw.error.is_some());
    assert_eq!(orch.active_model(), "mimo-v2.6");

    srv.abort();
}

#[tokio::test]
async fn live_ollama_five_model_stack_probe_if_running() {
    let dir = TempDir::new().unwrap();
    let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
    let orch = SonOrchestrator::bootstrap(Arc::new((*cfg).clone()), Arc::new(EventBus::new(32))).unwrap();
    if !orch.ollama.is_healthy().await {
        eprintln!("SKIPPED: live_ollama_five_model_stack_probe_if_running (Ollama offline)");
        return;
    }
    let cap = orch.model_manager.probe_capability(&orch.config.models).await;
    assert!(cap.main_model_ready, "qwen3.5:4b should be ready");
    assert!(cap.coding_model_ready, "mimo-v2.6 should be ready");
    assert!(cap.planner_model_ready, "Qwen3:8b should be ready");
    assert!(cap.vision_model_ready, "qwen3-vl:8b should be ready");
    assert!(cap.embed_model_ready, "nomic-embed-text:latest should be ready");
    let planner = orch
        .workflow
        .planner
        .select_local_model(&orch.ollama, &orch.gpu, None)
        .await
        .unwrap();
    assert_eq!(planner, "Qwen3:8b");
}
