use crate::event_bus::{EventBus, EventType};
use crate::health::{HealthMonitor, ServiceStatus};
use son_config::SonConfig;
use son_telemetry::PerformanceMetrics;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

/// Runtime lifecycle and supervision errors.
#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("Configuration failure: {0}")]
    Config(#[from] son_config::ConfigError),

    #[error("Telemetry failure: {0}")]
    Telemetry(#[from] son_telemetry::TelemetryError),

    #[error("Shutdown timed out while waiting for managed background tasks")]
    ShutdownTimeout,
}

/// Structured runtime supervisor owning shared services, managed tasks, and clean cancellation.
#[derive(Debug)]
pub struct RuntimeSupervisor {
    pub config: Arc<SonConfig>,
    pub event_bus: Arc<EventBus>,
    pub health: Arc<HealthMonitor>,
    pub metrics: Arc<PerformanceMetrics>,
    shutdown_token: CancellationToken,
    tasks: JoinSet<(&'static str, Result<(), String>)>,
}

impl RuntimeSupervisor {
    /// Build a supervisor from validated `SonConfig`.
    pub fn new(config: SonConfig) -> Result<Self, RuntimeError> {
        config.paths.ensure_directories()?;
        let event_bus = Arc::new(EventBus::new(config.runtime.event_bus_capacity));
        let health = Arc::new(HealthMonitor::new());
        let metrics = Arc::new(PerformanceMetrics::new());

        health.set_status(
            "runtime",
            ServiceStatus::Online,
            0.0,
            "supervisor initialized",
        );

        let mut start_payload = BTreeMap::new();
        start_payload.insert(
            "engine".to_string(),
            serde_json::Value::String(
                format!("{:?}", config.runtime.backend_engine).to_lowercase(),
            ),
        );
        event_bus.publish(EventType::SonStarted, "runtime", start_payload, None, None);

        Ok(Self {
            config: Arc::new(config),
            event_bus,
            health,
            metrics,
            shutdown_token: CancellationToken::new(),
            tasks: JoinSet::new(),
        })
    }

    /// Child cancellation token passed to every managed subsystem task.
    pub fn child_token(&self) -> CancellationToken {
        self.shutdown_token.child_token()
    }

    /// Spawn a named background task tracked by the supervisor's `JoinSet`.
    pub fn spawn_managed<F>(
        &mut self,
        name: &'static str,
        fut_factory: impl FnOnce(CancellationToken) -> F,
    ) where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        let token = self.child_token();
        let fut = fut_factory(token);
        self.tasks.spawn(async move {
            let res = fut.await;
            (name, res)
        });
    }

    /// Emit `SON_READY` telemetry once initialization completes.
    pub fn mark_ready(&self) {
        self.health
            .set_status("runtime", ServiceStatus::Online, 0.0, "ready");
        self.event_bus
            .publish(EventType::SonReady, "runtime", BTreeMap::new(), None, None);
    }

    /// Trigger cancellation and wait cleanly up to `grace_period` for all supervised tasks.
    pub async fn shutdown(mut self, grace_period: Duration) -> Result<(), RuntimeError> {
        tracing::info!("Initiating graceful SON Rust runtime shutdown...");
        self.event_bus.publish(
            EventType::SonShutdown,
            "runtime",
            BTreeMap::new(),
            None,
            None,
        );
        self.shutdown_token.cancel();

        let drain = async {
            while let Some(joined) = self.tasks.join_next().await {
                match joined {
                    Ok((name, Ok(()))) => {
                        tracing::debug!(task = name, "Managed task stopped cleanly")
                    }
                    Ok((name, Err(err))) => {
                        tracing::warn!(task = name, error = %err, "Managed task exited with error")
                    }
                    Err(join_err) => {
                        tracing::error!(error = %join_err, "Managed task panicked or aborted")
                    }
                }
            }
        };

        if tokio::time::timeout(grace_period, drain).await.is_err() {
            self.tasks.abort_all();
            return Err(RuntimeError::ShutdownTimeout);
        }

        self.health
            .set_status("runtime", ServiceStatus::Offline, 0.0, "shutdown complete");
        tracing::info!("SON Rust runtime shutdown complete.");
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[tokio::test]
    async fn supervisor_cancels_and_joins_managed_tasks_gracefully() {
        let dir = TempDir::new().expect("temp dir");
        let cfg = SonConfig::load_from_root(dir.path()).expect("config");
        let mut sup = RuntimeSupervisor::new(cfg).expect("supervisor");

        let mut rx = sup.event_bus.subscribe();
        sup.spawn_managed("heartbeat", |token| async move {
            token.cancelled().await;
            Ok(())
        });
        sup.mark_ready();

        let ready_ev = rx.recv().await.expect("ready event");
        assert_eq!(ready_ev.event_type, EventType::SonReady);

        sup.shutdown(Duration::from_secs(2))
            .await
            .expect("clean shutdown");
    }
}
