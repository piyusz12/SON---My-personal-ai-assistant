//! Unified 19-component subsystem health registry with legacy compatibility.
//!
//! Role in SON architecture:
//! - Maintains both the legacy 7-service map (`services`) expected by older IPC/UI
//!   clients and the richer 19-entry `CORE_COMPONENT_CATALOG` (`components`) tracking
//!   liveness vs. readiness, capabilities, `OperationErrorClass`, and recovery state.
//! - Populated by `SonOrchestrator::refresh_all_health_probes`, `RuntimeSupervisor`,
//!   and IPC transport tasks; read by `--health` CLI and `/health` HTTP/IPC endpoints.
//!
//! Crucial invariants:
//! - `set_status` automatically mirrors legacy status keys (`runtime`, `ipc`, etc.)
//!   into their canonical V4.5 component keys via `legacy_to_component_key`.
//! - All detail strings are scrubbed via `scrub_sensitive_text` before storage.

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use son_telemetry::{scrub_sensitive_text, OperationErrorClass};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// Legacy service state retained for wire compatibility alongside `ComponentHealthState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    Online,
    Offline,
    Degraded,
    Unknown,
}

/// Canonical V4.5 subsystem health state distinguishing availability, recovery, and disabled status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ComponentHealthState {
    Healthy,
    Degraded,
    Unavailable,
    Recovering,
    Disabled,
    #[default]
    Unknown,
}

impl ServiceStatus {
    pub fn to_health_state(self) -> ComponentHealthState {
        match self {
            Self::Online => ComponentHealthState::Healthy,
            Self::Offline => ComponentHealthState::Unavailable,
            Self::Degraded => ComponentHealthState::Degraded,
            Self::Unknown => ComponentHealthState::Unknown,
        }
    }
}

/// Point-in-time status entry for a legacy service key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServiceHealth {
    pub name: String,
    pub status: ServiceStatus,
    pub latency_ms: f64,
    pub details: String,
    pub last_checked: f64,
    pub consecutive_failures: u32,
}

/// Rich V4.5 health state distinguishing liveness, readiness, capabilities, failures, and recovery status.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ComponentHealthRecord {
    pub component_id: String,
    pub display_name: String,
    pub state: ComponentHealthState,
    pub liveness: bool,
    pub readiness: bool,
    pub capabilities: Vec<String>,
    pub last_success_epoch: f64,
    pub last_failure_epoch: Option<f64>,
    pub latest_failure: Option<String>,
    pub error_class: OperationErrorClass,
    pub recovery_state: String,
    pub restart_count: u32,
    pub consecutive_failures: u32,
    pub latency_ms: f64,
    pub details: String,
    pub requires_user_action: bool,
    pub suggested_user_action: Option<String>,
}

/// Serialized health report returned by `--health`, `/health`, and IPC `health` requests.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HealthSnapshot {
    pub status: String,
    pub backend: String,
    pub version: String,
    pub services: BTreeMap<String, ServiceHealth>,
    #[serde(default)]
    pub components: BTreeMap<String, ComponentHealthRecord>,
}

/// Authoritative catalog of all 19 SON V4.5 subsystems pre-seeded at startup.
pub const CORE_COMPONENT_CATALOG: &[(&str, &str)] = &[
    ("rust_backend", "Rust Backend"),
    ("wpf_desktop", "WPF Desktop"),
    ("named_pipe_ipc", "Named Pipe IPC"),
    ("http_ipc", "HTTP IPC"),
    ("websocket_ipc", "WebSocket IPC"),
    ("sqlite_structured", "SQLite Structured Memory"),
    ("sqlite_vector", "SQLite Vector Memory"),
    ("workflow_engine", "Workflow Engine"),
    ("automation_scheduler", "Automation Scheduler"),
    ("browser_sessions", "Browser Sessions"),
    ("windows_uia_worker", "Windows UIA STA Worker"),
    ("ollama", "Ollama Inference"),
    ("model_resource_manager", "Model Resource Manager"),
    ("gpu_telemetry", "GPU Telemetry"),
    ("audio_devices", "Audio Devices"),
    ("speech_to_text", "Speech-to-Text"),
    ("text_to_speech", "Text-to-Speech"),
    ("vision_ocr", "Vision & OCR"),
    ("background_supervisor", "Background Supervisor"),
    ("python_runtime", "Python Extensions Runtime"),
];

fn legacy_to_component_key(key: &str) -> &str {
    match key {
        "runtime" => "rust_backend",
        "ipc" => "named_pipe_ipc",
        "gpu" => "gpu_telemetry",
        "microphone" => "audio_devices",
        "tts" => "text_to_speech",
        "memory" => "sqlite_structured",
        other => other,
    }
}

fn now_epoch_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Thread-safe unified health registry tracking legacy services and all 19 V4.5 subsystem records.
#[derive(Debug)]
pub struct HealthMonitor {
    services: RwLock<BTreeMap<String, ServiceHealth>>,
    components: RwLock<BTreeMap<String, ComponentHealthRecord>>,
}

impl Default for HealthMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl HealthMonitor {
    pub fn new() -> Self {
        let mut services = BTreeMap::new();
        for (key, display) in [
            ("runtime", "Rust Runtime"),
            ("ollama", "Ollama (Brain)"),
            ("gpu", "GPU"),
            ("microphone", "Microphone"),
            ("tts", "TTS Engine"),
            ("memory", "Memory Engine"),
            ("ipc", "Named Pipe IPC"),
        ] {
            services.insert(
                key.to_string(),
                ServiceHealth {
                    name: display.to_string(),
                    status: ServiceStatus::Unknown,
                    latency_ms: 0.0,
                    details: String::new(),
                    last_checked: 0.0,
                    consecutive_failures: 0,
                },
            );
        }

        let mut components = BTreeMap::new();
        for (id, display) in CORE_COMPONENT_CATALOG {
            components.insert(
                (*id).to_string(),
                ComponentHealthRecord {
                    component_id: (*id).to_string(),
                    display_name: (*display).to_string(),
                    state: ComponentHealthState::Unknown,
                    liveness: false,
                    readiness: false,
                    capabilities: Vec::new(),
                    last_success_epoch: 0.0,
                    last_failure_epoch: None,
                    latest_failure: None,
                    error_class: OperationErrorClass::None,
                    recovery_state: "idle".to_string(),
                    restart_count: 0,
                    consecutive_failures: 0,
                    latency_ms: 0.0,
                    details: "Not probed yet".to_string(),
                    requires_user_action: false,
                    suggested_user_action: None,
                },
            );
        }

        Self {
            services: RwLock::new(services),
            components: RwLock::new(components),
        }
    }

    /// Legacy status update preserving backward compatibility while updating the corresponding unified component.
    pub fn set_status(
        &self,
        key: &str,
        status: ServiceStatus,
        latency_ms: f64,
        details: impl Into<String>,
    ) {
        let now = now_epoch_secs();
        let details_clean = scrub_sensitive_text(&details.into());

        // Lock scope 1: update legacy service entry before mapping to canonical component record.
        {
            let mut map = self.services.write();
            let entry = map.entry(key.to_string()).or_insert_with(|| ServiceHealth {
                name: key.to_string(),
                status,
                latency_ms,
                details: String::new(),
                last_checked: now,
                consecutive_failures: 0,
            });
            entry.status = status;
            entry.latency_ms = latency_ms;
            entry.details = details_clean.clone();
            entry.last_checked = now;
            if matches!(status, ServiceStatus::Offline | ServiceStatus::Degraded) {
                entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
            } else if status == ServiceStatus::Online {
                entry.consecutive_failures = 0;
            }
        }

        let comp_key = legacy_to_component_key(key);
        let mapped_state = status.to_health_state();
        let liveness = status != ServiceStatus::Offline;
        let readiness = status == ServiceStatus::Online;
        self.set_component_health(
            comp_key,
            mapped_state,
            liveness,
            readiness,
            Vec::new(),
            latency_ms,
            details_clean,
            if readiness {
                OperationErrorClass::None
            } else if status == ServiceStatus::Offline {
                OperationErrorClass::MissingDependency
            } else {
                OperationErrorClass::Transient
            },
            None,
        );
    }

    /// Update (or insert) a V4.5 component health record and track failure/recovery counters.
    #[allow(clippy::too_many_arguments)]
    pub fn set_component_health(
        &self,
        component_id: &str,
        state: ComponentHealthState,
        liveness: bool,
        readiness: bool,
        capabilities: Vec<String>,
        latency_ms: f64,
        details: impl Into<String>,
        error_class: OperationErrorClass,
        suggested_user_action: Option<String>,
    ) {
        let now = now_epoch_secs();
        let clean_details = scrub_sensitive_text(&details.into());
        let mut map = self.components.write();
        let rec = map
            .entry(component_id.to_string())
            .or_insert_with(|| ComponentHealthRecord {
                component_id: component_id.to_string(),
                display_name: component_id.to_string(),
                state,
                liveness,
                readiness,
                capabilities: Vec::new(),
                last_success_epoch: 0.0,
                last_failure_epoch: None,
                latest_failure: None,
                error_class,
                recovery_state: "idle".to_string(),
                restart_count: 0,
                consecutive_failures: 0,
                latency_ms,
                details: String::new(),
                requires_user_action: false,
                suggested_user_action: None,
            });

        rec.state = state;
        rec.liveness = liveness;
        rec.readiness = readiness;
        // Preserve any prior capability tags when a caller passes an empty capability list.
        if !capabilities.is_empty() {
            rec.capabilities = capabilities;
        }
        rec.latency_ms = (latency_ms * 100.0).round() / 100.0;
        rec.details = clean_details.clone();
        rec.error_class = error_class;
        rec.requires_user_action = error_class.requires_user_action();
        rec.suggested_user_action = suggested_user_action;

        match state {
            ComponentHealthState::Healthy => {
                rec.last_success_epoch = now;
                rec.consecutive_failures = 0;
                rec.recovery_state = "stable".to_string();
            }
            ComponentHealthState::Degraded | ComponentHealthState::Unavailable => {
                rec.last_failure_epoch = Some(now);
                rec.latest_failure = Some(clean_details);
                rec.consecutive_failures = rec.consecutive_failures.saturating_add(1);
                // Only overwrite recovery_state from idle/stable so an ongoing "recovering" marker stays visible.
                if rec.recovery_state == "stable" || rec.recovery_state == "idle" {
                    rec.recovery_state = if rec.requires_user_action {
                        "user_action_required".to_string()
                    } else {
                        "degraded".to_string()
                    };
                }
            }
            ComponentHealthState::Recovering => {
                rec.recovery_state = "recovering".to_string();
            }
            ComponentHealthState::Disabled => {
                rec.liveness = false;
                rec.readiness = false;
                rec.recovery_state = "disabled".to_string();
            }
            ComponentHealthState::Unknown => {}
        }
    }

    pub fn mark_recovering(&self, component_id: &str, details: impl Into<String>) {
        let mut map = self.components.write();
        if let Some(rec) = map.get_mut(component_id) {
            rec.state = ComponentHealthState::Recovering;
            rec.recovery_state = "recovering".to_string();
            rec.details = scrub_sensitive_text(&details.into());
        }
    }

    pub fn record_restart(&self, component_id: &str) {
        let mut map = self.components.write();
        if let Some(rec) = map.get_mut(component_id) {
            rec.restart_count = rec.restart_count.saturating_add(1);
        }
    }

    pub fn components_snapshot(&self) -> BTreeMap<String, ComponentHealthRecord> {
        self.components.read().clone()
    }

    /// Produce an atomic point-in-time health snapshot suitable for CLI or IPC serialization.
    pub fn snapshot(&self) -> HealthSnapshot {
        let services = self.services.read().clone();
        let components = self.components.read().clone();
        let any_offline = services
            .values()
            .any(|s| s.status == ServiceStatus::Offline)
            || components
                .values()
                .any(|c| c.state == ComponentHealthState::Unavailable);
        let any_degraded = services
            .values()
            .any(|s| s.status == ServiceStatus::Degraded)
            || components.values().any(|c| {
                matches!(
                    c.state,
                    ComponentHealthState::Degraded | ComponentHealthState::Recovering
                )
            });

        let overall = if any_offline || any_degraded {
            "degraded"
        } else {
            "healthy"
        };

        HealthSnapshot {
            status: overall.to_string(),
            backend: "rust".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            services,
            components,
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn tracks_failures_and_recovery() {
        let monitor = HealthMonitor::new();
        monitor.set_status("ollama", ServiceStatus::Offline, 0.0, "unreachable");
        let snap1 = monitor.snapshot();
        assert_eq!(snap1.status, "degraded");
        assert_eq!(snap1.services["ollama"].consecutive_failures, 1);
        assert_eq!(
            snap1.components["ollama"].state,
            ComponentHealthState::Unavailable
        );

        monitor.set_status("ollama", ServiceStatus::Online, 1.4, "ready");
        let snap2 = monitor.snapshot();
        assert_eq!(snap2.status, "healthy");
        assert_eq!(snap2.services["ollama"].consecutive_failures, 0);
        assert_eq!(
            snap2.components["ollama"].state,
            ComponentHealthState::Healthy
        );
    }
}
