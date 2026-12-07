//! Worker manifest schema, directory loader, and security invariant validator.
//!
//! # Role in SON
//! Every Python worker must provide a `worker_manifest.json` declaring its supported
//! operations, schema hints, resource limits, and least-privilege permissions before
//! `PythonRuntimeManager` allows startup or registration into `DefensiveToolRegistry`.
//!
//! # Fail-Closed Invariants
//! - Rejects `allow_arbitrary_code = true` in manifests.
//! - Rejects `entrypoint` traversal (`..`, absolute paths, non-`.py` files, or escapes outside worker dir).
//! - Caps `max_input_bytes` / `max_output_bytes` at `MAX_PROTOCOL_FRAME_BYTES` (16 MiB).

use crate::error::PythonRuntimeError;
use crate::protocol::MAX_PROTOCOL_FRAME_BYTES;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Expected schema version on every `worker_manifest.json`.
pub const CURRENT_MANIFEST_SCHEMA_VERSION: &str = "1.0";

/// JSON Schema subset describing one parameter of a worker operation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerParameterSpec {
    #[serde(rename = "type")]
    pub param_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, rename = "enum", skip_serializing_if = "Option::is_none")]
    pub enum_values: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Value>,
}

/// Typed declaration of a single operation exposed by a Python worker.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerOperationSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_risk_tier")]
    pub risk_tier: String,
    #[serde(default = "default_true")]
    pub idempotent: bool,
    #[serde(default)]
    pub parameters: HashMap<String, WorkerParameterSpec>,
    #[serde(default)]
    pub required: Vec<String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub allowed_file_formats: Vec<String>,
    #[serde(default)]
    pub output_schema_hint: Option<Value>,
}

/// Least-privilege capability and filesystem scope declared by a worker manifest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WorkerPermissions {
    /// Allowed read roots (`"workspace"`, `"data"`, `"screenshots"`, or validated relative/explicit dirs).
    pub allowed_roots: Vec<String>,
    /// Bounded output directories where files may be created (empty by default).
    pub allowed_write_roots: Vec<String>,
    /// Whether the worker requests outbound network access (blocked by default).
    pub allow_network: bool,
    /// Whether the worker may spawn child processes inside its Job Object (blocked by default).
    pub allow_subprocess: bool,
    /// Forbidden capability: must always be `false`; rejected by `validate_manifest`.
    pub allow_arbitrary_code: bool,
    /// Optional Ollama/local model identifiers declared for VRAM coordination.
    pub required_models: Vec<String>,
    /// Allowed file extensions (normalized lowercase with leading dot, e.g. `.pdf`, `.docx`).
    pub allowed_file_formats: Vec<String>,
}

impl Default for WorkerPermissions {
    fn default() -> Self {
        Self {
            allowed_roots: vec!["workspace".to_string(), "data".to_string()],
            allowed_write_roots: Vec::new(),
            allow_network: false,
            allow_subprocess: false,
            allow_arbitrary_code: false,
            required_models: Vec::new(),
            allowed_file_formats: Vec::new(),
        }
    }
}

/// Bounded memory, concurrency, timeout, and restart policy declared by a worker manifest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WorkerResourceLimits {
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
    pub memory_budget_mb: u64,
    pub cpu_percent_budget: u8,
    pub vram_budget_mb: u64,
    pub max_concurrency: usize,
    pub default_timeout_ms: u64,
    pub idle_shutdown_secs: u64,
    pub max_restarts: u32,
}

impl Default for WorkerResourceLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 2 * 1024 * 1024,
            max_output_bytes: 2 * 1024 * 1024,
            memory_budget_mb: 512,
            cpu_percent_budget: 50,
            vram_budget_mb: 0,
            max_concurrency: 1,
            default_timeout_ms: 30_000,
            idle_shutdown_secs: 120,
            max_restarts: 3,
        }
    }
}

/// Full parsed `worker_manifest.json` alongside its resolved disk location.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerManifest {
    pub schema_version: String,
    pub worker_id: String,
    pub version: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub description: String,
    pub entrypoint: String,
    #[serde(default = "default_py_min")]
    pub python_min_version: String,
    #[serde(default = "default_py_max")]
    pub python_max_version: String,
    #[serde(default)]
    pub required_packages: Vec<String>,
    #[serde(default)]
    pub optional_dependency_group: Option<String>,
    #[serde(default = "default_true")]
    pub enabled_by_default: bool,
    #[serde(default)]
    pub operations: Vec<WorkerOperationSpec>,
    #[serde(default)]
    pub permissions: WorkerPermissions,
    #[serde(default)]
    pub limits: WorkerResourceLimits,
    #[serde(skip)]
    pub worker_dir: PathBuf,
    #[serde(skip)]
    pub resolved_entrypoint: PathBuf,
}

fn default_risk_tier() -> String {
    "low".to_string()
}

fn default_true() -> bool {
    true
}

fn default_py_min() -> String {
    "3.12".to_string()
}

fn default_py_max() -> String {
    "3.15".to_string()
}

fn is_valid_identifier(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && raw
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// Validates a parsed `WorkerManifest` against all security and structural invariants.
pub fn validate_manifest(
    manifest: &mut WorkerManifest,
    worker_dir: &Path,
) -> Result<(), PythonRuntimeError> {
    let wid = manifest.worker_id.clone();
    if manifest.schema_version != CURRENT_MANIFEST_SCHEMA_VERSION {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: format!(
                "unsupported manifest schema_version '{}' (expected '{}')",
                manifest.schema_version, CURRENT_MANIFEST_SCHEMA_VERSION
            ),
        });
    }
    if !is_valid_identifier(&manifest.worker_id) {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: "worker_id must match ^[a-z0-9][a-z0-9_-]{0,63}$".to_string(),
        });
    }
    if manifest.version.trim().is_empty() {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: "version must not be empty".to_string(),
        });
    }
    if manifest.permissions.allow_arbitrary_code {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: "allow_arbitrary_code=true is permanently forbidden by SON security policy"
                .to_string(),
        });
    }
    if manifest.operations.is_empty() {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: "manifest must declare at least one operation".to_string(),
        });
    }

    let mut seen_ops = HashSet::new();
    for op in &manifest.operations {
        if !is_valid_identifier(&op.name) {
            return Err(PythonRuntimeError::ManifestInvalid {
                worker_id: wid,
                reason: format!("invalid operation name '{}'", op.name),
            });
        }
        if !seen_ops.insert(op.name.clone()) {
            return Err(PythonRuntimeError::ManifestInvalid {
                worker_id: wid,
                reason: format!("duplicate operation '{}'", op.name),
            });
        }
    }

    // Enforce safe relative `.py` entrypoint strictly inside `worker_dir`.
    let rel_entry = Path::new(&manifest.entrypoint);
    if rel_entry.is_absolute()
        || rel_entry.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::Prefix(_) | Component::RootDir
            )
        })
    {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: format!(
                "entrypoint '{}' must stay strictly relative inside worker directory",
                manifest.entrypoint
            ),
        });
    }
    if rel_entry.extension().and_then(|e| e.to_str()) != Some("py") {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: format!(
                "entrypoint '{}' must have .py extension",
                manifest.entrypoint
            ),
        });
    }

    let canon_dir = worker_dir
        .canonicalize()
        .map_err(|e| PythonRuntimeError::ManifestInvalid {
            worker_id: wid.clone(),
            reason: format!("cannot canonicalize worker directory: {e}"),
        })?;
    let joined_entry = worker_dir.join(rel_entry);
    let canon_entry =
        joined_entry
            .canonicalize()
            .map_err(|e| PythonRuntimeError::ManifestInvalid {
                worker_id: wid.clone(),
                reason: format!(
                    "entrypoint '{}' missing or unreadable: {e}",
                    manifest.entrypoint
                ),
            })?;
    if !canon_entry.starts_with(&canon_dir) || !canon_entry.is_file() {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: "entrypoint escapes worker directory or is not a regular file".to_string(),
        });
    }

    if manifest.limits.max_input_bytes == 0
        || manifest.limits.max_input_bytes > MAX_PROTOCOL_FRAME_BYTES
        || manifest.limits.max_output_bytes == 0
        || manifest.limits.max_output_bytes > MAX_PROTOCOL_FRAME_BYTES
    {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: format!(
                "max_input_bytes and max_output_bytes must be within 1..={MAX_PROTOCOL_FRAME_BYTES}"
            ),
        });
    }
    if manifest.limits.memory_budget_mb < 64 || manifest.limits.memory_budget_mb > 8192 {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: "memory_budget_mb must be within 64..=8192 MiB".to_string(),
        });
    }
    if manifest.limits.max_concurrency == 0 || manifest.limits.max_concurrency > 4 {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: "max_concurrency must be within 1..=4".to_string(),
        });
    }
    if manifest.limits.default_timeout_ms < 500 || manifest.limits.default_timeout_ms > 300_000 {
        return Err(PythonRuntimeError::ManifestInvalid {
            worker_id: wid,
            reason: "default_timeout_ms must be within 500..=300000 ms".to_string(),
        });
    }

    manifest.worker_dir = canon_dir;
    manifest.resolved_entrypoint = canon_entry;
    if manifest.display_name.trim().is_empty() {
        manifest.display_name = manifest.worker_id.clone();
    }
    Ok(())
}

/// Scans `<workers_dir>/*/worker_manifest.json` and validates every discovered worker manifest.
/// Malformed manifests are returned cleanly in the per-directory error vector without aborting valid workers.
pub fn load_worker_manifests(
    workers_dir: &Path,
) -> (Vec<WorkerManifest>, Vec<(PathBuf, PythonRuntimeError)>) {
    let mut valid = Vec::new();
    let mut errors = Vec::new();
    if !workers_dir.is_dir() {
        return (valid, errors);
    }
    let Ok(entries) = fs::read_dir(workers_dir) else {
        return (valid, errors);
    };

    let mut subdirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|de| de.path()))
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();

    for dir in subdirs {
        let manifest_path = dir.join("worker_manifest.json");
        if !manifest_path.is_file() {
            continue;
        }
        let dir_label = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
        match fs::read_to_string(&manifest_path) {
            Ok(raw) => match serde_json::from_str::<WorkerManifest>(&raw) {
                Ok(mut parsed) => match validate_manifest(&mut parsed, &dir) {
                    Ok(()) => valid.push(parsed),
                    Err(e) => errors.push((manifest_path, e)),
                },
                Err(e) => errors.push((
                    manifest_path,
                    PythonRuntimeError::ManifestInvalid {
                        worker_id: dir_label,
                        reason: format!("invalid JSON: {e}"),
                    },
                )),
            },
            Err(e) => errors.push((manifest_path, PythonRuntimeError::Io(e))),
        }
    }
    (valid, errors)
}
