//! Sanitized diagnostic support bundle preview and `.zip` exporter.
//!
//! Role in SON: Called by `ProtocolDispatcher` (`diagnostics.preview_bundle` and
//! `diagnostics.export_bundle`) to assemble system health, telemetry, circuit breakers,
//! and config metadata into a checksummed archive while explicitly excluding user secrets
//! and personal data (`excluded_categories()`).
//! Invariants:
//! - Target paths are validated through `SafeFilesystem::validate_path` and restricted to `.zip`.
//! - Exports emit both an audit trail entry (`DIAGNOSTIC_BUNDLE_EXPORTED`) and a diagnostic event.

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use son_core::SonOrchestrator;
use son_security::audit::AuditEventInput;
use son_telemetry::{DiagnosticCategory, DiagnosticSeverity, OperationErrorClass};
use son_windows::{SafeFilesystem, SystemMonitor};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

/// SHA-256 integrity entry for a single JSON file inside a diagnostic bundle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleFileChecksum {
    pub file: String,
    pub bytes: usize,
    pub sha256: String,
}

/// Top-level `manifest.json` written into exported diagnostic `.zip` archives.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticBundleManifest {
    pub schema_version: String,
    pub created_at_utc: String,
    pub son_version: String,
    pub backend_version: String,
    pub os_version: String,
    pub runtime_mode: String,
    pub excluded_sensitive_categories: Vec<String>,
    pub files: Vec<BundleFileChecksum>,
}

/// User-facing preview returned before writing a diagnostic bundle to disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticBundlePreview {
    pub requires_user_inspection: bool,
    pub excluded_sensitive_categories: Vec<String>,
    pub entries: Vec<BundleFileChecksum>,
    pub total_uncompressed_bytes: usize,
    pub redacted_error_count: u64,
    pub warning_note: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// Explicit list of sensitive data categories omitted from support bundles.
fn excluded_categories() -> Vec<String> {
    vec![
        "user_memory".to_string(),
        "conversation_history".to_string(),
        "workflow_content".to_string(),
        "passwords".to_string(),
        "api_keys".to_string(),
        "browser_credentials".to_string(),
        "approval_tokens".to_string(),
        "personal_documents".to_string(),
        "browser_cookies".to_string(),
    ]
}

/// Collects sanitized runtime snapshots from `SonOrchestrator` and computes per-file SHA-256 digests.
async fn collect_bundle_payloads(
    orch: &SonOrchestrator,
) -> (Vec<(String, Vec<u8>)>, DiagnosticBundleManifest) {
    let health_snap = orch.refresh_all_health_probes().await;
    let limits = orch.governor.evaluate_current();
    let sample = orch.governor.latest_sample();
    let diag_snap = orch.diagnostics.snapshot(250, None, None);
    let breakers = orch.circuit_breakers.snapshots();
    let tasks = orch.supervision.tasks_snapshot();
    let stages = orch.supervision.startup_stages();
    let shutdown_steps = orch.supervision.shutdown_steps();
    let mm_snap = orch.model_manager.snapshot();
    let py_snap = orch.python_runtime.snapshot();
    let sys_snap = SystemMonitor::snapshot();
    let struct_health = orch.memory.structured.check_health().ok();
    let vec_health = orch.memory.vectors.check_health().ok();

    let bundle_info = json!({
        "son_version": env!("CARGO_PKG_VERSION"),
        "backend_version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "rust_target": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        "runtime_mode": limits.effective_mode.as_str(),
        "configured_runtime_mode": limits.configured_mode.as_str(),
        "hardware_summary": {
            "logical_cpus": sys_snap.cpu_logical_cores,
            "ram_total_bytes": sys_snap.ram_total_bytes,
            "gpu_name": mm_snap.gpu.device_name,
            "vram_total_mb": mm_snap.gpu.vram_total_mb,
        },
        "excluded_sensitive_categories": excluded_categories(),
    });

    let config_metadata = json!({
        "main_model": orch.config.models.main_model,
        "coding_model": orch.config.models.coding_model,
        "planner_model": orch.config.models.planner_model,
        "vision_model": orch.config.models.vision_model,
        "embed_model": orch.config.models.embed_model,
        "context_window": orch.config.models.context_window,
        "internet_enabled": orch.config.runtime.internet_enabled,
        "ws_port": orch.config.runtime.ws_port,
        "max_ipc_message_bytes": orch.config.runtime.max_ipc_message_bytes,
        "performance_policy": orch.governor.policy(),
        "uia_worker": "son-uia-sta",
        "python_runtime": py_snap,
    });

    let resource_summary = json!({
        "limits": limits,
        "telemetry_sample": sample,
        "model_resources": mm_snap,
        "sqlite_structured": struct_health,
        "sqlite_vector": vec_health,
    });

    let tasks_doc = json!({
        "startup_stages": stages,
        "supervised_tasks": tasks,
        "shutdown_steps": shutdown_steps,
    });

    let raw_files: Vec<(&str, Value)> = vec![
        ("bundle_info.json", bundle_info),
        ("health_snapshot.json", json!(health_snap)),
        ("diagnostics.json", json!(diag_snap)),
        ("circuit_breakers.json", json!(breakers)),
        ("supervised_tasks.json", tasks_doc),
        ("config_metadata.json", config_metadata),
        ("resource_summary.json", resource_summary),
    ];

    let mut entries = Vec::with_capacity(raw_files.len());
    let mut manifest_files = Vec::with_capacity(raw_files.len());

    for (name, val) in raw_files {
        let bytes = serde_json::to_vec_pretty(&val).unwrap_or_else(|_| b"{}".to_vec());
        let sum = sha256_hex(&bytes);
        manifest_files.push(BundleFileChecksum {
            file: name.to_string(),
            bytes: bytes.len(),
            sha256: sum,
        });
        entries.push((name.to_string(), bytes));
    }

    let manifest = DiagnosticBundleManifest {
        schema_version: "1.0".to_string(),
        created_at_utc: Utc::now().to_rfc3339(),
        son_version: env!("CARGO_PKG_VERSION").to_string(),
        backend_version: env!("CARGO_PKG_VERSION").to_string(),
        os_version: format!("Windows ({})", std::env::consts::ARCH),
        runtime_mode: orch
            .governor
            .evaluate_current()
            .effective_mode
            .as_str()
            .to_string(),
        excluded_sensitive_categories: excluded_categories(),
        files: manifest_files,
    };

    (entries, manifest)
}

/// Builds a non-destructive preview of the diagnostic bundle for user confirmation in the UI.
pub async fn preview_support_bundle(orch: &SonOrchestrator) -> DiagnosticBundlePreview {
    let (_entries, manifest) = collect_bundle_payloads(orch).await;
    let total_bytes: usize = manifest.files.iter().map(|f| f.bytes).sum();
    let diag_snap = orch.diagnostics.snapshot(1, None, None);
    DiagnosticBundlePreview {
        requires_user_inspection: true,
        excluded_sensitive_categories: manifest.excluded_sensitive_categories,
        entries: manifest.files,
        total_uncompressed_bytes: total_bytes,
        redacted_error_count: diag_snap.errors_total,
        warning_note: "Contains sanitized system health, performance, and redacted error records only. Excludes memory, chats, workflow contents, tokens, and credentials. Review before saving locally.".to_string(),
    }
}

/// Writes the sanitized diagnostic bundle and `manifest.json` to a validated `.zip` path on disk.
pub async fn export_support_bundle(
    orch: &SonOrchestrator,
    dest_path: &str,
    correlation_id: Option<&str>,
) -> Result<Value, String> {
    // Reject traversal or disallowed destinations via SafeFilesystem before touching disk.
    let clean_path: PathBuf =
        SafeFilesystem::validate_path(dest_path, true).map_err(|e| e.to_string())?;
    if clean_path
        .extension()
        .and_then(|e| e.to_str())
        .is_none_or(|ext| !ext.eq_ignore_ascii_case("zip"))
    {
        return Err("Diagnostic support bundle target path must end in .zip".to_string());
    }
    if let Some(parent) = clean_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let (entries, manifest) = collect_bundle_payloads(orch).await;
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let manifest_sha256 = sha256_hex(&manifest_bytes);

    let file = File::create(&clean_path).map_err(|e| e.to_string())?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    for (name, bytes) in &entries {
        zip.start_file(name, opts).map_err(|e| e.to_string())?;
        zip.write_all(bytes).map_err(|e| e.to_string())?;
    }
    zip.start_file("manifest.json", opts)
        .map_err(|e| e.to_string())?;
    zip.write_all(&manifest_bytes).map_err(|e| e.to_string())?;
    zip.finish().map_err(|e| e.to_string())?;

    orch.audit.log_event(AuditEventInput {
        event_type: "DIAGNOSTIC_BUNDLE_EXPORTED",
        actor: "system_health",
        session_id: "",
        request_id: correlation_id,
        tool_name: Some("diagnostics.export_bundle"),
        arguments: None,
        risk_level: Some("LOW"),
        approval_id: None,
        status: "SUCCESS",
        details: BTreeMap::from([
            (
                "bundle_path".to_string(),
                json!(clean_path.display().to_string()),
            ),
            ("manifest_sha256".to_string(), json!(manifest_sha256)),
        ]),
    });

    orch.diagnostics.record(
        DiagnosticSeverity::Info,
        DiagnosticCategory::Operation,
        "diagnostics",
        correlation_id.map(str::to_string),
        None,
        None,
        "export_support_bundle",
        0.0,
        "ok",
        OperationErrorClass::None,
        format!("Support bundle written to {}", clean_path.display()),
    );

    Ok(json!({
        "status": "SUCCESS",
        "path": clean_path.display().to_string(),
        "manifest_sha256": manifest_sha256,
        "manifest": manifest,
    }))
}
