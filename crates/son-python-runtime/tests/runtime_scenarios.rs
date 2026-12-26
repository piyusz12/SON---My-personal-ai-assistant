//! Phase 12 Rust runtime integration tests for `son-python-runtime` (Scenarios 1-20).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::json;
use son_config::SonConfig;
use son_python_runtime::{
    discover_python_runtime, validate_python_executable, PythonRuntimeError, PythonRuntimeManager,
    PythonRuntimeSource, WorkerLifecycleState, WorkerManifest,
};
use son_runtime::CircuitBreakerRegistry;
use son_security::SecurityAuditLogger;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

fn repo_python_dir() -> PathBuf {
    PathBuf::from(r"C:\AI\SON\python")
}

struct EnvVarGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, val: &str) -> Self {
        let prev = std::env::var_os(key);
        std::env::set_var(key, val);
        Self { key, prev }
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

fn setup_test_manager(temp: &TempDir) -> (Arc<SonConfig>, Arc<PythonRuntimeManager>, PathBuf) {
    let mut cfg = SonConfig::load_from_root(temp.path()).expect("load config");
    cfg.paths.ensure_directories().expect("dirs");
    // Point workers dir to repo python workers, using SON-managed venv if available.
    cfg.paths.python_dir = repo_python_dir();
    let cfg = Arc::new(cfg);
    let audit_path = cfg.paths.logs_dir.join("security_audit.jsonl");
    let audit = Arc::new(SecurityAuditLogger::new(&audit_path));
    let breakers = Arc::new(CircuitBreakerRegistry::new());
    let mgr = Arc::new(PythonRuntimeManager::new(
        Arc::clone(&cfg),
        audit,
        None,
        breakers,
    ));
    (cfg, mgr, audit_path)
}

#[tokio::test]
async fn scenarios_1_to_10_discovery_manifest_invocation_size_and_timeout() {
    let temp = TempDir::new().expect("tempdir");
    let (cfg, mgr, audit_path) = setup_test_manager(&temp);

    // Scenario 1: Detect valid SON-managed Python runtime.
    let rt = discover_python_runtime(&cfg);
    assert!(
        rt.available,
        "Expected managed Python runtime: {}",
        rt.reason
    );

    // Scenario 2: Reject unsupported / non-existent Python executable.
    let bad_py = validate_python_executable(
        &temp.path().join("nonexistent_python.exe"),
        PythonRuntimeSource::ExplicitlyConfigured,
    );
    assert!(matches!(
        bad_py,
        Err(PythonRuntimeError::RuntimeUnavailable(_))
    ));

    // Scenario 5: Reject malformed / forbidden arbitrary code manifests.
    let bad_dir = temp.path().join("bad_worker");
    fs::create_dir_all(&bad_dir).unwrap();
    fs::write(bad_dir.join("worker.py"), "print('hi')").unwrap();
    let mut bad_manifest: WorkerManifest = serde_json::from_value(json!({
        "schema_version": "1.0",
        "worker_id": "bad_worker",
        "version": "1.0.0",
        "entrypoint": "worker.py",
        "operations": [{ "name": "op1" }],
        "permissions": { "allow_arbitrary_code": true }
    }))
    .unwrap();
    let err = son_python_runtime::validate_manifest(&mut bad_manifest, &bad_dir).unwrap_err();
    assert!(matches!(err, PythonRuntimeError::ManifestInvalid { .. }));

    // Scenarios 3 & 4: On-demand worker startup + handshake validation.
    let started = mgr
        .start_worker("document_worker")
        .await
        .expect("start document_worker");
    assert_eq!(started.state, WorkerLifecycleState::Ready);
    assert!(started.pid.is_some());

    // Scenario 14: Prevent duplicate startup under concurrent start_worker calls.
    let (s1, s2) = tokio::join!(
        mgr.start_worker("document_worker"),
        mgr.start_worker("document_worker")
    );
    assert_eq!(s1.unwrap().pid, s2.unwrap().pid);

    // Scenario 6: Reject unknown operation.
    let unk = mgr
        .invoke(
            "document_worker",
            "no_such_op",
            json!({}),
            "corr_1",
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(unk, PythonRuntimeError::UnknownOperation { .. }));

    // Scenario 7: Reject missing required parameter.
    let missing_arg = mgr
        .invoke(
            "document_worker",
            "extract_text",
            json!({}),
            "corr_2",
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(missing_arg, PythonRuntimeError::InvalidRequest(_)));

    // Scenario 9: Enforce input frame size limit (`max_input_bytes` for ai_ml_worker).
    let oversized_str = "a".repeat(5 * 1024 * 1024);
    let too_big = mgr
        .invoke(
            "ai_ml_worker",
            "extract_structured_fields",
            json!({ "text": oversized_str }),
            "corr_big",
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        too_big,
        PythonRuntimeError::MessageTooLarge { .. }
    ));

    // Scenario 19: Prevent arbitrary code execution attempts.
    let exec_err = mgr
        .invoke(
            "ai_ml_worker",
            "eval",
            json!({ "code": "import os" }),
            "corr_eval",
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(exec_err, PythonRuntimeError::PermissionDenied(_)));

    // Scenario 17: Reject filesystem access outside allowed_roots (write to system dir / parent escape).
    let outside = mgr
        .invoke(
            "document_worker",
            "extract_text",
            json!({ "path": r"C:\Windows\System32\drivers\etc\hosts" }),
            "corr_escape",
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(outside, PythonRuntimeError::PermissionDenied(_)));

    // Valid end-to-end Rust -> Python -> Rust invocation with allowed data file + Scenario 20 Audit check.
    let sample_txt = cfg.paths.data_dir.join("v47_probe.txt");
    fs::write(&sample_txt, "SON V4.7 polyglot integration passed.").unwrap();
    let ok_res = mgr
        .invoke(
            "document_worker",
            "extract_text",
            json!({ "path": sample_txt }),
            "corr_ok",
            CancellationToken::new(),
        )
        .await
        .expect("extract_text ok");
    assert!(ok_res.result["text"]
        .as_str()
        .unwrap_or_default()
        .contains("SON V4.7 polyglot integration passed."));

    let audit_log = fs::read_to_string(&audit_path).unwrap_or_default();
    assert!(audit_log.contains("PYTHON_WORKER_EXECUTION"));

    // Scenario 11: Cooperative cancellation cleanly aborts request.
    let cancel_tok = CancellationToken::new();
    cancel_tok.cancel();
    let cancel_err = mgr
        .invoke(
            "ai_ml_worker",
            "extract_structured_fields",
            json!({ "text": "Name: Son" }),
            "corr_cancel",
            cancel_tok,
        )
        .await
        .unwrap_err();
    assert!(matches!(cancel_err, PythonRuntimeError::Cancelled { .. }));

    mgr.shutdown_all().await;
}

#[tokio::test]
async fn scenarios_12_to_18_secret_redaction_crash_restart_timeout_and_network_isolation() {
    let temp = TempDir::new().expect("tempdir");

    // Set sensitive parent env vars and ensure spawned Python workers do NOT receive them!
    let _ipc_token_guard = EnvVarGuard::set("SON_IPC_TOKEN", "super_secret_ipc_token_12345");
    let _e2b_key_guard = EnvVarGuard::set("E2B_API_KEY", "e2b_secret_key_do_not_leak");

    let custom_py_dir = temp.path().join("py_custom");
    let worker_dir = custom_py_dir.join("workers").join("probe_worker");
    fs::create_dir_all(&worker_dir).unwrap();

    fs::write(
        worker_dir.join("worker_manifest.json"),
        serde_json::to_string_pretty(&json!({
            "schema_version": "1.0",
            "worker_id": "probe_worker",
            "version": "1.0.0",
            "entrypoint": "worker.py",
            "permissions": {
                "allowed_roots": ["data"],
                "allowed_write_roots": [],
                "allow_network": false,
                "allow_subprocess": false,
                "allow_arbitrary_code": false
            },
            "limits": {
                "default_timeout_ms": 1500,
                "max_restarts": 2,
                "idle_shutdown_secs": 5,
                "memory_budget_mb": 256
            },
            "operations": [
                { "name": "inspect_env", "idempotent": true },
                { "name": "try_network", "idempotent": false },
                { "name": "crash_once", "idempotent": true },
                { "name": "sleep_forever", "idempotent": false, "timeout_ms": 600 }
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    let common_dir = repo_python_dir().join("workers");
    fs::write(
        worker_dir.join("worker.py"),
        format!(
            r#"import os, socket, sys, time
from pathlib import Path
sys.path.insert(0, r"{}")
from common.protocol import WorkerHost

STATE = Path(r"{}") / "crashed.flag"
host = WorkerHost("probe_worker", "1.0.0")

def op_inspect_env(ctx):
    return {{
        "has_ipc_token": "SON_IPC_TOKEN" in os.environ,
        "has_e2b_key": "E2B_API_KEY" in os.environ,
    }}

def op_try_network(ctx):
    s = socket.socket()
    try:
        s.connect(("93.184.216.34", 80))
        return {{"connected": True}}
    finally:
        s.close()

def op_crash_once(ctx):
    if not STATE.exists():
        STATE.write_text("1", encoding="utf-8")
        os._exit(99)
    return {{"recovered": True}}

def op_sleep_forever(ctx):
    time.sleep(5.0)
    return {{"done": True}}

host.register("inspect_env", op_inspect_env)
host.register("try_network", op_try_network)
host.register("crash_once", op_crash_once)
host.register("sleep_forever", op_sleep_forever)
sys.exit(host.run_stdio_forever())
"#,
            common_dir.display(),
            temp.path().display()
        ),
    )
    .unwrap();

    let mut cfg = SonConfig::load_from_root(temp.path()).expect("cfg");
    cfg.paths.ensure_directories().unwrap();
    cfg.paths.python_dir = custom_py_dir;
    // Point explicitly to our managed venv python if present
    let managed = repo_python_dir()
        .join(".venv")
        .join("Scripts")
        .join("python.exe");
    if managed.is_file() {
        cfg.python.configured_executable = Some(managed.display().to_string());
    }
    let cfg = Arc::new(cfg);
    let audit = Arc::new(SecurityAuditLogger::new(
        cfg.paths.logs_dir.join("audit.jsonl"),
    ));
    let breakers = Arc::new(CircuitBreakerRegistry::new());
    let mgr = Arc::new(PythonRuntimeManager::new(cfg, audit, None, breakers));

    // Scenario 16: Verify secret environment variables are completely stripped.
    let env_out = mgr
        .invoke(
            "probe_worker",
            "inspect_env",
            json!({}),
            "c_env",
            CancellationToken::new(),
        )
        .await
        .expect("inspect_env");
    assert_eq!(env_out.result["has_ipc_token"], json!(false));
    assert_eq!(env_out.result["has_e2b_key"], json!(false));

    // Scenario 18: Unauthorized outbound network call fails closed.
    let net_err = mgr
        .invoke(
            "probe_worker",
            "try_network",
            json!({}),
            "c_net",
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        net_err,
        PythonRuntimeError::OperationFailed { .. }
    ));
    assert!(net_err.to_string().to_ascii_lowercase().contains("blocked"));

    // Scenarios 12 & 13: Worker crashes on first attempt, auto-restarts once cleanly for idempotent op.
    let recovered = mgr
        .invoke(
            "probe_worker",
            "crash_once",
            json!({}),
            "c_crash",
            CancellationToken::new(),
        )
        .await
        .expect("crash_once recovered after bounded restart");
    assert_eq!(recovered.result["recovered"], json!(true));
    let snap = mgr.snapshot();
    assert_eq!(snap.workers[0].restart_count, 1);

    // Scenario 10: Timeout kills worker process and records timeout cleanly.
    let timeout_err = mgr
        .invoke(
            "probe_worker",
            "sleep_forever",
            json!({}),
            "c_to",
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(timeout_err, PythonRuntimeError::Timeout { .. }));

    mgr.shutdown_all().await;
}
