use axum::{response::Html, routing::get, Router};
use serde_json::json;
use son_browser::{BrowserNetworkPolicy, LaunchSessionOptions};
use son_config::SonConfig;
use son_core::{HostAgent, IpcMessageEnvelope, SonOrchestrator};
use son_ipc::ProtocolDispatcher;
use son_runtime::EventBus;
use son_windows::{ScreenInputController, SystemMonitor, WindowManager};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new()?;
    let mut cfg = match SonConfig::load_from_root(dir.path()) {
        Ok(c) => c,
        Err(_) => SonConfig::load()?,
    };
    cfg.paths = son_config::PathsConfig::from_root(dir.path());
    let _ = cfg.paths.ensure_directories();
    cfg.models.ollama_host = "http://127.0.0.1:1".to_string();
    let cfg = Arc::new(cfg);

    let events = Arc::new(EventBus::new(64));
    let orch = SonOrchestrator::bootstrap(Arc::clone(&cfg), events)?;
    let agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let disp = ProtocolDispatcher::new(agent);

    let app = Router::new().route(
        "/",
        get(|| async {
            Html(
                "<!doctype html><html><head><title>SON Benchmark Page</title></head><body><h1>Workstation Probe</h1><p>Measuring CDP launch, DOM inspect, screenshot and UIA latencies.</p><button id=\"ok\">OK</button></body></html>",
            )
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let origin = format!("127.0.0.1:{}", addr.port());
    let portal = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let sys_before = SystemMonitor::snapshot();
    let gpu_before = orch.gpu.snapshot();

    // 1. Browser CDP Launch, Navigate, Inspect, Capture, Close
    let mut browser_launch_ms = None;
    let mut browser_nav_ms = None;
    let mut browser_inspect_ms = None;
    let mut browser_capture_ms = None;
    let mut browser_close_ms = None;

    if !orch.browser.installed_browsers().is_empty() {
        let mut allowed_local = HashSet::new();
        allowed_local.insert(origin.clone());
        let policy = BrowserNetworkPolicy {
            allowed_local_origins: allowed_local,
            ..BrowserNetworkPolicy::default()
        };

        let t0 = Instant::now();
        let sess = orch
            .browser
            .launch_session(LaunchSessionOptions {
                preferred_browser: None,
                headless: true,
                persistent_profile_name: None,
                network_policy: policy,
            })
            .await?;
        browser_launch_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);

        let url = format!("http://{origin}/");
        let t1 = Instant::now();
        let _ = orch
            .browser
            .navigate(&sess.session_id, None, &url, 15.0)
            .await?;
        browser_nav_ms = Some(t1.elapsed().as_secs_f64() * 1000.0);

        let t2 = Instant::now();
        let _ = orch
            .browser
            .inspect_page(&sess.session_id, None, Some(4000))
            .await?;
        browser_inspect_ms = Some(t2.elapsed().as_secs_f64() * 1000.0);

        let t3 = Instant::now();
        let _ = orch
            .browser
            .capture_screenshot(&sess.session_id, None)
            .await?;
        browser_capture_ms = Some(t3.elapsed().as_secs_f64() * 1000.0);

        let t4 = Instant::now();
        orch.browser.close_session(&sess.session_id, true)?;
        browser_close_ms = Some(t4.elapsed().as_secs_f64() * 1000.0);
    }

    // 2. Windows List + Notepad Launch / UIA Inspect / Type / Read / Capture
    let t_list = Instant::now();
    let wins = orch.computer_use.list_windows("");
    let win_list_ms = t_list.elapsed().as_secs_f64() * 1000.0;

    let mut notepad_launch_ms = None;
    let mut uia_inspect_ms = None;
    let mut uia_type_ms = None;
    let mut win_capture_ms = None;

    if ScreenInputController::check_capture_environment().interactive {
        let note = dir.path().join("bench_note.txt");
        std::fs::write(&note, "")?;
        let t_nl = Instant::now();
        let (pid, _win) = orch.computer_use.launch_application(
            "notepad",
            &[note.to_string_lossy().into_owned()],
            Some("Notepad"),
        )?;
        notepad_launch_ms = Some(t_nl.elapsed().as_secs_f64() * 1000.0);

        let t_ui = Instant::now();
        let _ = orch.computer_use.inspect_window("Notepad", 40)?;
        uia_inspect_ms = Some(t_ui.elapsed().as_secs_f64() * 1000.0);

        let t_tp = Instant::now();
        let _ = orch
            .computer_use
            .enter_text("Notepad", None, None, "SON V4.1 Benchmark Run")?;
        uia_type_ms = Some(t_tp.elapsed().as_secs_f64() * 1000.0);

        let shot = dir.path().join("bench_notepad.jpg");
        let t_cap = Instant::now();
        let _ = orch.computer_use.capture_window_to_file("Notepad", &shot)?;
        win_capture_ms = Some(t_cap.elapsed().as_secs_f64() * 1000.0);

        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F", "/T"])
            .output();
        if let Ok(w) = WindowManager::find_best_window("bench_note") {
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &w.resolved_pid.to_string(), "/F", "/T"])
                .output();
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    // 3. End-to-End Multi-Step Browser Workflow Latency
    let t_wf = Instant::now();
    let created = disp
        .dispatch_envelope(IpcMessageEnvelope {
            protocol_version: "1.0".to_string(),
            message_id: "b1".to_string(),
            request_id: "br1".to_string(),
            message_type: "REQUEST".to_string(),
            action: "workflow.create".to_string(),
            timestamp: 0.0,
            payload: Some(json!({
                "schema_version": "1.0",
                "objective": "Benchmark Browser Workflow",
                "user_id": "usr_primary"
            })),
            error: None,
        })
        .await;
    let wf_id = created.payload["workflow"]["workflow_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let out_file = dir.path().join("bench_summary.txt");
    let url = format!("http://{origin}/");
    let plan = json!({
        "schema_version": "1.0",
        "planner_model": "bench",
        "summary": "Benchmark end-to-end browser inspect + local file write",
        "steps": [
            {
                "step_id": "s1",
                "title": "Launch Chrome",
                "description": "Launch isolated session",
                "tool_name": "browser.launch",
                "arguments": { "headless": true, "allowed_local_origins": [origin] },
                "dependencies": [],
                "expected_result": "Launched",
                "completion_condition": { "type": "non_empty_output" }
            },
            {
                "step_id": "s2",
                "title": "Navigate page",
                "description": "Navigate benchmark page",
                "tool_name": "browser.navigate",
                "arguments": { "session_id": "{{s1.session_id}}", "url": url },
                "dependencies": ["s1"],
                "expected_result": "Navigated",
                "completion_condition": { "type": "non_empty_output" }
            },
            {
                "step_id": "s3",
                "title": "Inspect page",
                "description": "Extract page brief",
                "tool_name": "browser.inspect_page",
                "arguments": { "session_id": "{{s1.session_id}}" },
                "dependencies": ["s1", "s2"],
                "expected_result": "Inspected",
                "completion_condition": { "type": "output_contains", "text": "Workstation Probe" }
            },
            {
                "step_id": "s4",
                "title": "Write brief",
                "description": "Persist local summary",
                "tool_name": "create_file",
                "arguments": { "path": out_file.to_string_lossy(), "content": "{{s3.summary_report}}", "overwrite": true },
                "dependencies": ["s3"],
                "expected_result": "Saved",
                "completion_condition": { "type": "file_exists", "path_arg": "path" }
            },
            {
                "step_id": "s5",
                "title": "Close browser",
                "description": "Close session",
                "tool_name": "browser.close",
                "arguments": { "session_id": "{{s1.session_id}}", "clear_profile_data": true },
                "dependencies": ["s1", "s4"],
                "expected_result": "Closed",
                "completion_condition": { "type": "non_empty_output" }
            }
        ]
    });
    let planned = disp
        .dispatch_envelope(IpcMessageEnvelope {
            protocol_version: "1.0".to_string(),
            message_id: "b2".to_string(),
            request_id: "br2".to_string(),
            message_type: "REQUEST".to_string(),
            action: "workflow.plan".to_string(),
            timestamp: 0.0,
            payload: Some(json!({
                "schema_version": "1.0",
                "workflow_id": wf_id,
                "plan": plan,
                "auto_execute": true,
                "wait": true
            })),
            error: None,
        })
        .await;
    let wf_total_ms = t_wf.elapsed().as_secs_f64() * 1000.0;

    orch.browser.close_all_sessions();
    portal.abort();

    let sys_after = SystemMonitor::snapshot();
    let gpu_after = orch.gpu.snapshot();

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "browser_launch_ms": browser_launch_ms,
            "browser_navigate_ms": browser_nav_ms,
            "browser_inspect_page_ms": browser_inspect_ms,
            "browser_capture_screenshot_ms": browser_capture_ms,
            "browser_close_ms": browser_close_ms,
            "windows_list_count": wins.len(),
            "windows_list_ms": win_list_ms,
            "notepad_launch_ms": notepad_launch_ms,
            "uia_inspect_ms": uia_inspect_ms,
            "uia_enter_text_verified_ms": uia_type_ms,
            "window_capture_ms": win_capture_ms,
            "e2e_browser_workflow_state": planned.payload["workflow"]["state"],
            "e2e_browser_workflow_ms": wf_total_ms,
            "active_browser_sessions_after_cleanup": orch.browser.list_sessions().len(),
            "ram_used_mb_before": sys_before.ram_used_bytes / (1024 * 1024),
            "ram_used_mb_after": sys_after.ram_used_bytes / (1024 * 1024),
            "vram_used_mb_before": gpu_before.vram_used_mb,
            "vram_used_mb_after": gpu_after.vram_used_mb,
            "vram_total_mb": gpu_after.vram_total_mb,
        }))?
    );

    Ok(())
}
