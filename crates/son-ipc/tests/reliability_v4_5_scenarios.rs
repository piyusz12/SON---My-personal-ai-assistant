#![allow(clippy::expect_used, clippy::unwrap_used)]

use rusqlite::Connection;
use serde_json::json;
use son_config::SonConfig;
use son_core::{
    HostAgent, InterfaceRequest, IpcMessageEnvelope, OrchestrationStatus, SonOrchestrator,
};
use son_ipc::ProtocolDispatcher;
use son_models::ModelTaskKind;
use son_runtime::{
    classify_operation_safety, CircuitBreakerConfig, CircuitState, ComponentHealthState,
    ResourcePressureState, ResourceTelemetrySample, RetrySafety, RuntimeSupervisor, StartupStage,
    SupervisionRegistry, TaskRetryPolicy,
};
use son_telemetry::{
    scrub_sensitive_text, DiagnosticBuffer, DiagnosticCategory, DiagnosticSeverity,
    OperationErrorClass,
};
use son_windows::UiaClient;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use zip::ZipArchive;

#[tokio::test]
async fn scenarios_01_to_15_subsystem_failures_recovery_and_workflow_continuity() {
    let dir = TempDir::new().expect("temp dir");
    let mut cfg = SonConfig::load_from_root(dir.path()).expect("cfg");
    cfg.paths = son_config::PathsConfig::from_root(dir.path());
    cfg.paths.ensure_directories().expect("dirs");
    // 1. Ollama unavailable during startup
    cfg.models.ollama_host = "http://127.0.0.1:9".to_string();

    let mut sup = RuntimeSupervisor::new(cfg.clone()).expect("supervisor");
    let orch = SonOrchestrator::bootstrap_with_runtime(
        Arc::clone(&sup.config),
        Arc::clone(&sup.event_bus),
        Arc::clone(&sup.health),
        Arc::clone(&sup.diagnostics),
        Arc::clone(&sup.circuit_breakers),
        Arc::clone(&sup.registry),
    )
    .expect("bootstrap");

    let host_agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let dispatcher = ProtocolDispatcher::new(Arc::clone(&host_agent));

    // Verify 1. Ollama unavailable reported cleanly without marking healthy; deterministic host ops still succeed
    let h1 = orch.refresh_all_health_probes().await;
    assert_eq!(
        h1.components["ollama"].state,
        ComponentHealthState::Unavailable
    );
    assert!(!h1.components["ollama"].liveness);
    assert!(!h1.components["ollama"].readiness);
    // 10. Vision OCR works cleanly while missing/offline vision model degrades gracefully and camera stays locked!
    let cam_st = orch.vision.privacy.tick_standby_check();
    assert!(!cam_st.camera_enabled);
    assert_ne!(
        h1.components["vision_ocr"].state,
        ComponentHealthState::Healthy
    );
    assert!(!orch.vision.privacy.tick_standby_check().camera_enabled);

    // 2. Ollama fails during inference -> trips circuit breaker cleanly & never switches to cloud
    let req =
        InterfaceRequest::new("usr_primary", "desktop", "Explain quantum gravity briefly").unwrap();
    let chat_err = host_agent.handle_request(req).await;
    assert_eq!(chat_err.status, OrchestrationStatus::Error);
    assert!(!orch
        .diagnostics
        .snapshot(20, Some(DiagnosticCategory::Error), Some("ollama"))
        .records
        .is_empty());

    // 3, 4 & 5. SQLite integrity health check, safe backup (no DB deletion!), transient lock & failed transaction safety
    let struct_health = orch
        .memory
        .structured
        .check_health()
        .expect("sqlite check_health");
    assert!(struct_health.integrity_ok);
    let vec_health = orch
        .memory
        .vectors
        .check_health()
        .expect("vector check_health");
    assert!(vec_health.integrity_ok);
    let backup_res = orch
        .recover_subsystem("sqlite_backup", Some("corr-3"))
        .await;
    assert!(backup_res.is_ok());

    // Simulate failed transaction leaving existing structured data intact
    let db_path = cfg.paths.memory_dir.join("son_structured.db");
    orch.memory
        .remember_fact("Father likes filter coffee", "preference")
        .unwrap();
    let ext_conn = Connection::open(&db_path).expect("second conn");
    let _ = ext_conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO facts(fact, category, confidence, created_at) VALUES (NULL, NULL, 1.0, 'now');");
    let _ = ext_conn.execute_batch("ROLLBACK;");
    drop(ext_conn);
    assert!(!orch
        .memory
        .structured
        .get_facts(Some("preference"), 10)
        .unwrap()
        .is_empty());

    // Verify busy/locked behavior safely errors within bounded timeout instead of panicking or deleting DB
    let lock_conn = Connection::open(&db_path).expect("lock conn");
    lock_conn
        .execute_batch("PRAGMA busy_timeout = 10; BEGIN EXCLUSIVE;")
        .expect("exclusive lock");
    let tx_blocked = ext_or_busy_check(&db_path);
    assert!(tx_blocked.is_err());
    lock_conn.execute_batch("ROLLBACK;").unwrap();
    drop(lock_conn);

    // 6, 7 & 28. Browser reconcile + preventing auto recovery when non-idempotent action was in flight
    let br_rep = orch.browser.reconcile_sessions();
    assert_eq!(br_rep.active_sessions, 0);
    assert_eq!(
        classify_operation_safety(OperationErrorClass::Transient, false),
        RetrySafety::NeverRetryAutomatically
    );

    // 8. UIA worker clean reset without dual workers
    let uia_client = UiaClient::new();
    let uia_rep = uia_client.reset_worker();
    assert_eq!(uia_rep.restart_count, 1);
    assert!(uia_rep.worker_alive);
    drop(uia_client);

    // 9. Audio device recovery works cleanly in-process without backend restart
    let audio_rec = orch
        .recover_subsystem("audio_devices", Some("corr-audio"))
        .await;
    assert!(audio_rec.is_ok());

    // 11 & 12. IPC ping/handshake + system.health + system.recovery_action confirmation gates
    let hs: IpcMessageEnvelope = serde_json::from_value(json!({
        "action": "handshake",
        "request_id": "corr-hs-1",
        "payload": { "client_type": "wpf_desktop", "client_version": "4.5.0" }
    }))
    .unwrap();
    let _ = dispatcher.dispatch_envelope(hs).await;
    let health_ipc: IpcMessageEnvelope = serde_json::from_value(json!({
        "action": "system.health",
        "request_id": "corr-health-1",
        "payload": {}
    }))
    .unwrap();
    let hr = dispatcher.dispatch_envelope(health_ipc).await;
    assert_eq!(hr.error, None);
    assert_eq!(
        hr.payload["health_snapshot"]["components"]["wpf_desktop"]["state"],
        "healthy"
    );

    // Confirmation gate rejects unconfirmed sqlite_backup over IPC
    let unconf: IpcMessageEnvelope = serde_json::from_value(json!({
        "action": "system.recovery_action",
        "request_id": "corr-rec-unconf",
        "payload": { "component": "sqlite_backup", "confirmed": false }
    }))
    .unwrap();
    let ur = dispatcher.dispatch_envelope(unconf).await;
    assert!(ur.error.is_some());

    // 13 & 14. Interrupted Running workflow recovers safely across restart boundary without duplicating steps
    let wf = orch
        .workflow
        .create_workflow("V4.5 crash recovery test", "usr_primary", "sess-1")
        .unwrap();
    let plan_ipc: IpcMessageEnvelope = serde_json::from_value(json!({
        "action": "workflow.plan",
        "request_id": "corr-wf-plan",
        "payload": {
            "schema_version": "1.0",
            "workflow_id": wf.workflow_id,
            "auto_execute": false,
            "plan": {
                "schema_version": "1.0",
                "summary": "Safe one-step recovery check",
                "steps": [{
                    "step_id": "s1",
                    "title": "Create probe note",
                    "description": "Deterministic low-risk step",
                    "tool_name": "create_file",
                    "arguments": {
                        "path": dir.path().join("wf_recovery_probe.txt").to_string_lossy(),
                        "content": "recovery test",
                        "overwrite": true
                    },
                    "risk_level": "Low",
                    "requires_approval": false,
                    "dependencies": [],
                    "expected_result": "file created",
                    "max_retries": 0,
                    "idempotent": true
                }]
            }
        }
    }))
    .unwrap();
    let pr = dispatcher.dispatch_envelope(plan_ipc).await;
    assert_eq!(pr.error, None);
    let wf_db = cfg.paths.memory_dir.join("son_workflows.db");
    let wf_conn = Connection::open(&wf_db).unwrap();
    wf_conn
        .execute(
            "UPDATE workflows SET state = 'Running', boot_id = 'prior-crashed-boot' WHERE workflow_id = ?1",
            rusqlite::params![wf.workflow_id],
        )
        .unwrap();
    drop(wf_conn);
    let rec_report = orch.workflow.recover_on_startup().unwrap();
    assert!(
        !rec_report.recovered_to_paused.is_empty()
            || !rec_report.marked_recovery_required.is_empty()
    );

    // 15 & 27. Background supervised task restarts up to bound & stops on user-action errors
    let crash_counter = Arc::new(AtomicU32::new(0));
    let cc = Arc::clone(&crash_counter);
    sup.spawn_supervised(
        "injected_sched",
        "scheduler",
        vec![],
        TaskRetryPolicy {
            max_restarts: 2,
            base_backoff_ms: 10,
            max_backoff_ms: 40,
            jitter_ms: 5,
            shutdown_deadline_ms: 500,
        },
        move |_| {
            let c = Arc::clone(&cc);
            async move {
                c.fetch_add(1, Ordering::Relaxed);
                Err((
                    OperationErrorClass::Transient,
                    "simulated crash".to_string(),
                ))
            }
        },
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(crash_counter.load(Ordering::Relaxed), 3);

    // Shutdown cleanly
    orch.graceful_shutdown_cleanup();
    assert!(sup.registry.shutdown_steps().len() >= 8);
    sup.shutdown(Duration::from_secs(2))
        .await
        .expect("shutdown ok");
}

fn ext_or_busy_check(db_path: &std::path::Path) -> Result<(), rusqlite::Error> {
    let conn = Connection::open(db_path)?;
    conn.execute_batch("PRAGMA busy_timeout = 5; BEGIN IMMEDIATE;")?;
    conn.execute_batch("ROLLBACK;")?;
    Ok(())
}

#[tokio::test]
async fn scenarios_16_to_28_breakers_pressure_bundles_saturation_and_dependencies() {
    let dir = TempDir::new().expect("temp dir");
    let mut cfg = SonConfig::load_from_root(dir.path()).expect("cfg");
    cfg.paths = son_config::PathsConfig::from_root(dir.path());
    cfg.paths.ensure_directories().expect("dirs");
    cfg.models.ollama_host = "http://127.0.0.1:9".to_string();

    let sup = RuntimeSupervisor::new(cfg.clone()).expect("sup");
    let orch = SonOrchestrator::bootstrap_with_runtime(
        Arc::clone(&sup.config),
        Arc::clone(&sup.event_bus),
        Arc::clone(&sup.health),
        Arc::clone(&sup.diagnostics),
        Arc::clone(&sup.circuit_breakers),
        Arc::clone(&sup.registry),
    )
    .expect("bootstrap");

    // 16 & 17. High and Critical resource pressure throttle concurrency & gate expensive models
    let high_lim = orch.governor.update_telemetry(ResourceTelemetrySample {
        ram_used_bytes: 13_800_000_000,
        ram_total_bytes: 16_000_000_000,
        ..Default::default()
    });
    assert_eq!(high_lim.pressure_state, ResourcePressureState::High);
    assert_eq!(high_lim.max_concurrent_workflows, 1);

    let crit_lim = orch.governor.update_telemetry(ResourceTelemetrySample {
        vram_used_mb: 7_900,
        vram_total_mb: 8_188,
        ..Default::default()
    });
    assert_eq!(crit_lim.pressure_state, ResourcePressureState::Critical);
    assert!(!crit_lim.allow_new_expensive_model_loads);
    let nonessential_rejected = orch
        .model_manager
        .begin_inference("qwen3-vl:8b", ModelTaskKind::Vision, true)
        .await;
    assert!(nonessential_rejected.is_err());

    // 18, 19 & 20. Circuit breaker opens, recovers via HalfOpen -> Closed, and enforces retry budget
    orch.circuit_breakers.configure(
        "mcp",
        CircuitBreakerConfig {
            failure_threshold: 2,
            cooldown_ms: 20,
            half_open_max_probes: 1,
        },
    );
    orch.circuit_breakers
        .record_failure("mcp", OperationErrorClass::Transient, "e1");
    let op = orch
        .circuit_breakers
        .record_failure("mcp", OperationErrorClass::Transient, "e2");
    assert_eq!(op.state, CircuitState::Open);
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(
        orch.circuit_breakers.allow_request("mcp"),
        Ok(CircuitState::HalfOpen)
    );
    let cl = orch.circuit_breakers.record_success("mcp");
    assert_eq!(cl.state, CircuitState::Closed);

    // 21. Dependency startup order violation rejected cleanly
    let reg = SupervisionRegistry::new();
    let bad_order = reg.advance_stage(StartupStage::IpcReady, "out of order");
    assert!(bad_order.is_err());

    // 22. Graceful shutdown with active workflows/tasks completes cleanly within deadline
    let mut shut_sup = RuntimeSupervisor::new(cfg.clone()).unwrap();
    shut_sup.spawn_managed("active_worker", |tok| async move {
        tok.cancelled().await;
        Ok(())
    });
    assert!(shut_sup.shutdown(Duration::from_secs(2)).await.is_ok());

    // 23, 24 & 25. Diagnostic export redacts secrets, excludes private memory, handles malformed input & bad sink
    let bad_buf = DiagnosticBuffer::new(32, 100.0);
    bad_buf.attach_log_dir("NUL:\\bad_sink_dir_v45");
    bad_buf.record(
        DiagnosticSeverity::Error,
        DiagnosticCategory::Error,
        "test",
        Some("corr-sec".to_string()),
        None,
        None,
        "op",
        10.0,
        "failed",
        OperationErrorClass::Authentication,
        "token=SECRET_XYZ Bearer secret999 \u{0000}\u{0007} sk-abcdefghijklmnopqrstuvwxyz01",
    );
    assert!(!bad_buf.snapshot(10, None, None).sink_healthy);
    assert_eq!(
        scrub_sensitive_text("api_key=MY_PRIVATE_KEY_123 \u{0000} ok"),
        "api_key=[REDACTED] \u{0000} ok"
    );

    orch.memory
        .remember_fact("SECRET_PERSONAL_FACT_DO_NOT_EXPORT", "private")
        .unwrap();
    orch.diagnostics.record(
        DiagnosticSeverity::Error,
        DiagnosticCategory::Error,
        "ipc",
        Some("corr-export".to_string()),
        None,
        None,
        "handshake",
        5.0,
        "denied",
        OperationErrorClass::Authentication,
        "SON_IPC_TOKEN=SUPERSECRETTOKEN123 Bearer bearersecretvalue",
    );

    let host_agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let dispatcher = ProtocolDispatcher::new(host_agent);
    let zip_path = dir.path().join("support_v45.zip");

    let unconfirmed_export: IpcMessageEnvelope = serde_json::from_value(json!({
        "action": "diagnostics.export_bundle",
        "request_id": "exp-0",
        "payload": { "path": zip_path.to_string_lossy(), "confirmed": false }
    }))
    .unwrap();
    assert!(dispatcher
        .dispatch_envelope(unconfirmed_export)
        .await
        .error
        .is_some());

    let confirmed_export: IpcMessageEnvelope = serde_json::from_value(json!({
        "action": "diagnostics.export_bundle",
        "request_id": "exp-1",
        "payload": { "path": zip_path.to_string_lossy(), "confirmed": true }
    }))
    .unwrap();
    let exp_resp = dispatcher.dispatch_envelope(confirmed_export).await;
    assert_eq!(exp_resp.error, None);
    assert!(zip_path.is_file());

    // Inspect ZIP contents to verify manifest checksums + ZERO secret/memory leakage
    let f = File::open(&zip_path).unwrap();
    let mut zip = ZipArchive::new(f).unwrap();
    let mut saw_manifest = false;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).unwrap();
        let name = entry.name().map(|c| c.to_string()).unwrap_or_default();
        let mut text = String::new();
        entry.read_to_string(&mut text).unwrap();
        assert!(!text.contains("SUPERSECRETTOKEN123"));
        assert!(!text.contains("bearersecretvalue"));
        assert!(!text.contains("SECRET_PERSONAL_FACT_DO_NOT_EXPORT"));
        if name == "manifest.json" {
            saw_manifest = true;
            assert!(text.contains("sha256"));
            assert!(text.contains("user_memory"));
        }
    }
    assert!(saw_manifest);

    // 26. Long-running event queue saturation stays bounded without deadlock or unbounded memory growth
    let mut lag_rx = orch.events.subscribe();
    for idx in 0..800 {
        orch.events.publish(
            son_runtime::EventType::SystemStatus,
            "saturation",
            BTreeMap::from([("i".to_string(), json!(idx))]),
            None,
            None,
        );
    }
    assert!(orch.events.recent_events(1000).len() <= 500);
    assert!(lag_rx.try_recv().is_err()); // lagged cleanly without panicking

    sup.shutdown(Duration::from_secs(2)).await.unwrap();
}

#[tokio::test]
async fn v46_health_probe_cache_and_parallel_execution_stay_fast() {
    let dir = TempDir::new().unwrap();
    let mut cfg = SonConfig::load_from_root(dir.path()).unwrap();
    cfg.paths.ensure_directories().unwrap();
    cfg.models.ollama_host = "http://127.0.0.1:9".to_string();

    let sup = RuntimeSupervisor::new(cfg.clone()).expect("supervisor");
    let orch = SonOrchestrator::bootstrap_with_runtime(
        Arc::clone(&sup.config),
        Arc::clone(&sup.event_bus),
        Arc::clone(&sup.health),
        Arc::clone(&sup.diagnostics),
        Arc::clone(&sup.circuit_breakers),
        Arc::clone(&sup.registry),
    )
    .expect("orch");

    let cold_start = std::time::Instant::now();
    let cold_snap = orch.health_probes_cached_or_refresh(true).await;
    let cold_ms = cold_start.elapsed().as_secs_f64() * 1000.0;
    assert!(cold_snap.components.contains_key("sqlite_structured"));
    assert!(cold_snap.components.contains_key("text_to_speech"));
    assert!(cold_snap.components.contains_key("vision_ocr"));

    let hot_start = std::time::Instant::now();
    let hot_snap = orch.health_probes_cached_or_refresh(false).await;
    let hot_ms = hot_start.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(hot_snap.components.len(), cold_snap.components.len());
    assert!(
        hot_ms < 10.0,
        "Cached singleflight health probe should return in <10ms, took {hot_ms:.2}ms (cold={cold_ms:.2}ms)"
    );

    // Also verify IPC response envelopes preserve request_id and action in their proper fields.
    let agent = Arc::new(son_core::HostAgent::new(Arc::clone(&orch)));
    let disp = son_ipc::ProtocolDispatcher::new(agent);
    let req = son_core::IpcMessageEnvelope {
        protocol_version: "1.0".to_string(),
        message_id: "m1".to_string(),
        request_id: "req_corr_123".to_string(),
        message_type: "REQUEST".to_string(),
        action: "ping".to_string(),
        timestamp: 0.0,
        payload: None,
        error: None,
    };
    let resp = disp.dispatch_envelope(req).await;
    assert_eq!(resp.request_id, "req_corr_123");
    assert_eq!(resp.action, "ping");

    sup.shutdown(Duration::from_secs(2)).await.unwrap();
}
