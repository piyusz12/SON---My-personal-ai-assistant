//! Managed Python AI/ML & Document Worker Runtime (`son-python-runtime`).
//!
//! # Role in SON V4.7
//! Provides process discovery, manifest validation, Windows Job Object resource isolation,
//! versioned length-prefixed stdin/stdout JSON IPC, bounded restarts, circuit breaking,
//! idle worker teardown, and secret-free environment sanitization for optional Python workers.
//!
//! # Architectural Boundaries
//! - Rust (`son-security`, `son-tools`, `son-workflow`) retains sole authorization authority.
//! - Base SON runs without requiring Python when no managed/configured runtime is present.
//! - Zero `unsafe` code here: kernel Job Object isolation delegates cleanly to `son-windows`.

pub mod error;
pub mod manager;
pub mod manifest;
pub mod protocol;
pub mod runtime_discovery;
pub mod worker;

pub use error::PythonRuntimeError;
pub use manager::{
    PythonRuntimeManager, PythonRuntimeSnapshot, PythonWorkerSummary, WorkerInvocationOutcome,
};
pub use manifest::{
    load_worker_manifests, validate_manifest, WorkerManifest, WorkerOperationSpec,
    WorkerPermissions, WorkerResourceLimits, CURRENT_MANIFEST_SCHEMA_VERSION,
};
pub use protocol::{
    WorkerBudgetPayload, WorkerExecutionStatus, WorkerPermissionsPayload, WorkerRequest,
    WorkerResponse, MAX_PROTOCOL_FRAME_BYTES, PROTOCOL_VERSION,
};
pub use runtime_discovery::{
    discover_python_runtime, inspect_worker_dependencies, validate_python_executable,
    PythonEnvironmentCheck, PythonRuntimeInfo, PythonRuntimeSource, MIN_PYTHON_VERSION,
};
pub use worker::WorkerLifecycleState;
