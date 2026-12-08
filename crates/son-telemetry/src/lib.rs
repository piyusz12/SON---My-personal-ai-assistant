//! Structured diagnostic logging, request latency tracing, and percentile metrics.
//!
//! Diagnostic logs (`logs/son.log`) are strictly separate from the security
//! audit trail (`logs/security_audit.jsonl`, owned by `son-security`).
//!
//! Role in SON architecture:
//! - Initializes the global `tracing` subscriber writing to stderr (compact or JSON)
//!   and a daily-rotating non-blocking JSON log file under `logs/`.
//! - Exposes `PerformanceMetrics` for bounded rolling operation latency percentiles
//!   and re-exports `DiagnosticBuffer` / `scrub_sensitive_text` from `diagnostics`.
//!
//! Crucial invariants:
//! - `TelemetryGuard` holds the `WorkerGuard` for the background file writer thread;
//!   dropping it prematurely stops flushing buffered log lines.
//! - `init_logging` uses `try_init()` so repeated calls in tests remain idempotent.

pub mod diagnostics;
pub use diagnostics::{
    scrub_context_untruncated, scrub_json_value, scrub_sensitive_text, DiagnosticBuffer,
    DiagnosticCategory, DiagnosticRecord, DiagnosticSeverity, DiagnosticsSnapshot,
    OperationErrorClass,
};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::time::Instant;
use thiserror::Error;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

/// Telemetry initialization errors.
#[derive(Debug, Error)]
pub enum TelemetryError {
    #[error("Failed to initialize diagnostic log directory '{path}': {source}")]
    LogDir {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

/// Guard keeping background non-blocking log writer threads alive until drop.
#[derive(Debug)]
pub struct TelemetryGuard {
    _file_guard: WorkerGuard,
}

/// Initialize workspace `tracing` subscriber with stderr + daily rolling `son.log`.
pub fn init_logging(logs_dir: &Path, json_console: bool) -> Result<TelemetryGuard, TelemetryError> {
    std::fs::create_dir_all(logs_dir).map_err(|source| TelemetryError::LogDir {
        path: logs_dir.display().to_string(),
        source,
    })?;

    let file_appender = tracing_appender::rolling::daily(logs_dir, "son.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,son_backend=info,son_core=info,son_runtime=info"));

    let file_layer = fmt::layer()
        .with_writer(non_blocking)
        .with_ansi(false)
        .json();

    if json_console {
        let _ = tracing_subscriber::registry()
            .with(env_filter)
            .with(file_layer)
            .with(fmt::layer().json())
            .try_init();
    } else {
        let _ = tracing_subscriber::registry()
            .with(env_filter)
            .with(file_layer)
            .with(fmt::layer().compact())
            .try_init();
    }

    Ok(TelemetryGuard { _file_guard: guard })
}

/// Statistical summary for one measured operation (matches `core/metrics.py`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OperationStats {
    pub count: usize,
    pub avg_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
}

/// Thread-safe rolling timing aggregator (last 1,000 samples per operation).
#[derive(Debug, Default)]
pub struct PerformanceMetrics {
    samples: Mutex<HashMap<String, VecDeque<f64>>>,
}

impl PerformanceMetrics {
    const MAX_SAMPLES: usize = 1000;

    pub fn new() -> Self {
        Self::default()
    }

    /// Record a duration in milliseconds for `operation`.
    // Cap rolling sample window at MAX_SAMPLES to keep memory O(1) across long daemon runs.
    pub fn record(&self, operation: impl Into<String>, duration_ms: f64) {
        let mut guard = self.samples.lock();
        let queue = guard.entry(operation.into()).or_default();
        if queue.len() >= Self::MAX_SAMPLES {
            queue.pop_front();
        }
        queue.push_back(duration_ms);
    }

    /// Measure a synchronous closure and record its latency automatically.
    pub fn measure<F, R>(&self, operation: &str, f: F) -> R
    where
        F: FnOnce() -> R,
    {
        let start = Instant::now();
        let result = f();
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        self.record(operation, ms);
        result
    }

    /// Compute percentiles (`avg`, `p50`, `p95`, `p99`) for `operation`.
    pub fn get_stats(&self, operation: &str) -> Option<OperationStats> {
        let guard = self.samples.lock();
        let queue = guard.get(operation)?;
        if queue.is_empty() {
            return None;
        }
        let mut sorted: Vec<f64> = queue.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        let len = sorted.len();
        let sum: f64 = sorted.iter().sum();

        // Map percentile in [0, 1] to a valid sorted index without underflow/overflow.
        let idx = |pct: f64| -> usize {
            let raw = (len as f64 * pct).floor() as usize;
            raw.min(len.saturating_sub(1))
        };

        Some(OperationStats {
            count: len,
            avg_ms: sum / len as f64,
            p50_ms: sorted[len / 2],
            p95_ms: sorted[idx(0.95)],
            p99_ms: sorted[idx(0.99)],
        })
    }

    /// Clear all recorded samples.
    pub fn clear(&self) {
        self.samples.lock().clear();
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn computes_percentiles_accurately() {
        let metrics = PerformanceMetrics::new();
        for v in 1..=100 {
            metrics.record("intent_classify", v as f64);
        }
        let stats = metrics.get_stats("intent_classify").expect("stats present");
        assert_eq!(stats.count, 100);
        assert!((stats.avg_ms - 50.5).abs() < 0.01);
        assert!((stats.p50_ms - 51.0).abs() < 0.01);
        assert!(stats.p95_ms >= 95.0);
        assert!(stats.p99_ms >= 99.0);
    }

    #[test]
    fn enforces_rolling_cap_of_1000() {
        let metrics = PerformanceMetrics::new();
        for i in 0..1500 {
            metrics.record("op", i as f64);
        }
        let stats = metrics.get_stats("op").expect("stats");
        assert_eq!(stats.count, 1000);
    }

    #[test]
    fn initializes_logging_into_temp_dir() {
        let dir = TempDir::new().expect("temp dir");
        let _guard = init_logging(dir.path(), false).expect("init logging");
        tracing::info!("test diagnostic event");
    }
}
