use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// Health state of a single SON subsystem (matches `core/health.py`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    Online,
    Offline,
    Degraded,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServiceHealth {
    pub name: String,
    pub status: ServiceStatus,
    pub latency_ms: f64,
    pub details: String,
    pub last_checked: f64,
    pub consecutive_failures: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HealthSnapshot {
    pub status: String,
    pub backend: String,
    pub version: String,
    pub services: BTreeMap<String, ServiceHealth>,
}

/// Thread-safe health registry tracking runtime subsystems.
#[derive(Debug)]
pub struct HealthMonitor {
    services: RwLock<BTreeMap<String, ServiceHealth>>,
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
        Self {
            services: RwLock::new(services),
        }
    }

    /// Update status for a single named service.
    pub fn set_status(
        &self,
        key: &str,
        status: ServiceStatus,
        latency_ms: f64,
        details: impl Into<String>,
    ) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);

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
        entry.details = details.into();
        entry.last_checked = now;
        if matches!(status, ServiceStatus::Offline | ServiceStatus::Degraded) {
            entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        } else if status == ServiceStatus::Online {
            entry.consecutive_failures = 0;
        }
    }

    /// Produce an atomic point-in-time health snapshot suitable for CLI or IPC serialization.
    pub fn snapshot(&self) -> HealthSnapshot {
        let services = self.services.read().clone();
        let any_offline = services
            .values()
            .any(|s| s.status == ServiceStatus::Offline);
        let any_degraded = services
            .values()
            .any(|s| s.status == ServiceStatus::Degraded);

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

        monitor.set_status("ollama", ServiceStatus::Online, 1.4, "ready");
        let snap2 = monitor.snapshot();
        assert_eq!(snap2.status, "healthy");
        assert_eq!(snap2.services["ollama"].consecutive_failures, 0);
    }
}
