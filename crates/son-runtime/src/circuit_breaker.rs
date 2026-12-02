use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use son_telemetry::OperationErrorClass;
use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetrySafety {
    SafeToRetry,
    RetryAfterVerification,
    NeverRetryAutomatically,
    RequiresUserIntervention,
}

/// Classify whether an operation may be retried without risking duplicate side effects or futile loops.
pub fn classify_operation_safety(
    error_class: OperationErrorClass,
    is_idempotent: bool,
) -> RetrySafety {
    match error_class {
        OperationErrorClass::None => RetrySafety::SafeToRetry,
        OperationErrorClass::Configuration
        | OperationErrorClass::Authentication
        | OperationErrorClass::MissingDependency
        | OperationErrorClass::UserInterventionRequired => RetrySafety::RequiresUserIntervention,
        OperationErrorClass::Permanent => RetrySafety::NeverRetryAutomatically,
        OperationErrorClass::Transient => {
            if is_idempotent {
                RetrySafety::SafeToRetry
            } else {
                RetrySafety::NeverRetryAutomatically
            }
        }
        OperationErrorClass::ProcessTerminated | OperationErrorClass::ResourceExhaustion => {
            if is_idempotent {
                RetrySafety::RetryAfterVerification
            } else {
                RetrySafety::NeverRetryAutomatically
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CircuitBreakerConfig {
    pub failure_threshold: u32,
    pub cooldown_ms: u64,
    pub half_open_max_probes: u32,
}

impl Default for CircuitBreakerConfig {
    fn default() -> Self {
        Self {
            failure_threshold: 3,
            cooldown_ms: 15_000,
            half_open_max_probes: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CircuitBreakerSnapshot {
    pub component: String,
    pub state: CircuitState,
    pub consecutive_failures: u32,
    pub total_failures: u64,
    pub opened_count: u64,
    pub half_open_probes: u32,
    pub last_error: Option<String>,
    pub last_error_class: OperationErrorClass,
    pub last_transition_epoch: f64,
    pub config: CircuitBreakerConfig,
}

#[derive(Debug)]
struct BreakerEntry {
    config: CircuitBreakerConfig,
    state: CircuitState,
    consecutive_failures: u32,
    total_failures: u64,
    opened_count: u64,
    half_open_probes: u32,
    opened_at: Option<Instant>,
    last_error: Option<String>,
    last_error_class: OperationErrorClass,
    last_transition_epoch: f64,
}

impl BreakerEntry {
    fn new(config: CircuitBreakerConfig) -> Self {
        Self {
            config,
            state: CircuitState::Closed,
            consecutive_failures: 0,
            total_failures: 0,
            opened_count: 0,
            half_open_probes: 0,
            opened_at: None,
            last_error: None,
            last_error_class: OperationErrorClass::None,
            last_transition_epoch: now_epoch_secs(),
        }
    }

    fn snapshot(&self, name: &str) -> CircuitBreakerSnapshot {
        CircuitBreakerSnapshot {
            component: name.to_string(),
            state: self.state,
            consecutive_failures: self.consecutive_failures,
            total_failures: self.total_failures,
            opened_count: self.opened_count,
            half_open_probes: self.half_open_probes,
            last_error: self.last_error.clone(),
            last_error_class: self.last_error_class,
            last_transition_epoch: self.last_transition_epoch,
            config: self.config.clone(),
        }
    }
}

fn now_epoch_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Reusable bounded circuit breaker registry preventing cascading retries across unstable dependencies.
#[derive(Debug)]
pub struct CircuitBreakerRegistry {
    breakers: Mutex<BTreeMap<String, BreakerEntry>>,
}

impl Default for CircuitBreakerRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl CircuitBreakerRegistry {
    pub fn new() -> Self {
        let mut map = BTreeMap::new();
        map.insert(
            "ollama".to_string(),
            BreakerEntry::new(CircuitBreakerConfig {
                failure_threshold: 3,
                cooldown_ms: 15_000,
                half_open_max_probes: 2,
            }),
        );
        map.insert(
            "mcp".to_string(),
            BreakerEntry::new(CircuitBreakerConfig {
                failure_threshold: 3,
                cooldown_ms: 20_000,
                half_open_max_probes: 1,
            }),
        );
        map.insert(
            "browser".to_string(),
            BreakerEntry::new(CircuitBreakerConfig {
                failure_threshold: 3,
                cooldown_ms: 10_000,
                half_open_max_probes: 2,
            }),
        );
        map.insert(
            "vision_model".to_string(),
            BreakerEntry::new(CircuitBreakerConfig {
                failure_threshold: 2,
                cooldown_ms: 30_000,
                half_open_max_probes: 1,
            }),
        );
        map.insert(
            "optional_services".to_string(),
            BreakerEntry::new(CircuitBreakerConfig {
                failure_threshold: 4,
                cooldown_ms: 25_000,
                half_open_max_probes: 2,
            }),
        );
        Self {
            breakers: Mutex::new(map),
        }
    }

    pub fn configure(&self, component: impl Into<String>, cfg: CircuitBreakerConfig) {
        let mut map = self.breakers.lock();
        map.insert(component.into(), BreakerEntry::new(cfg));
    }

    /// Check if requests to `component` are permitted; advances `Open` -> `HalfOpen` after cooldown.
    pub fn allow_request(&self, component: &str) -> Result<CircuitState, String> {
        let mut map = self.breakers.lock();
        let entry = map
            .entry(component.to_string())
            .or_insert_with(|| BreakerEntry::new(CircuitBreakerConfig::default()));

        match entry.state {
            CircuitState::Closed => Ok(CircuitState::Closed),
            CircuitState::Open => {
                let elapsed = entry.opened_at.map_or(Duration::ZERO, |t| t.elapsed());
                if elapsed >= Duration::from_millis(entry.config.cooldown_ms) {
                    entry.state = CircuitState::HalfOpen;
                    entry.half_open_probes = 1;
                    entry.last_transition_epoch = now_epoch_secs();
                    Ok(CircuitState::HalfOpen)
                } else {
                    Err(format!(
                        "Circuit breaker OPEN for '{component}' ({} failures; cooldown {} ms remaining)",
                        entry.consecutive_failures,
                        entry
                            .config
                            .cooldown_ms
                            .saturating_sub(elapsed.as_millis() as u64)
                    ))
                }
            }
            CircuitState::HalfOpen => {
                if entry.half_open_probes < entry.config.half_open_max_probes {
                    entry.half_open_probes += 1;
                    Ok(CircuitState::HalfOpen)
                } else {
                    Err(format!(
                        "Circuit breaker HALF-OPEN probe limit reached for '{component}'"
                    ))
                }
            }
        }
    }

    pub fn record_success(&self, component: &str) -> CircuitBreakerSnapshot {
        let mut map = self.breakers.lock();
        let entry = map
            .entry(component.to_string())
            .or_insert_with(|| BreakerEntry::new(CircuitBreakerConfig::default()));
        if entry.state != CircuitState::Closed {
            entry.last_transition_epoch = now_epoch_secs();
        }
        entry.state = CircuitState::Closed;
        entry.consecutive_failures = 0;
        entry.half_open_probes = 0;
        entry.opened_at = None;
        entry.last_error = None;
        entry.last_error_class = OperationErrorClass::None;
        entry.snapshot(component)
    }

    pub fn record_failure(
        &self,
        component: &str,
        error_class: OperationErrorClass,
        reason: impl Into<String>,
    ) -> CircuitBreakerSnapshot {
        let mut map = self.breakers.lock();
        let entry = map
            .entry(component.to_string())
            .or_insert_with(|| BreakerEntry::new(CircuitBreakerConfig::default()));
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        entry.total_failures = entry.total_failures.saturating_add(1);
        entry.last_error = Some(son_telemetry::scrub_sensitive_text(&reason.into()));
        entry.last_error_class = error_class;

        // Auth/config/missing-dependency or HalfOpen failures trip Open immediately
        let immediate_open = error_class.requires_user_action()
            || entry.state == CircuitState::HalfOpen
            || entry.consecutive_failures >= entry.config.failure_threshold;

        if immediate_open && entry.state != CircuitState::Open {
            entry.state = CircuitState::Open;
            entry.opened_at = Some(Instant::now());
            entry.opened_count = entry.opened_count.saturating_add(1);
            entry.half_open_probes = 0;
            entry.last_transition_epoch = now_epoch_secs();
        }
        entry.snapshot(component)
    }

    pub fn force_open(&self, component: &str, reason: impl Into<String>) -> CircuitBreakerSnapshot {
        let mut map = self.breakers.lock();
        let entry = map
            .entry(component.to_string())
            .or_insert_with(|| BreakerEntry::new(CircuitBreakerConfig::default()));
        entry.state = CircuitState::Open;
        entry.opened_at = Some(Instant::now());
        entry.opened_count = entry.opened_count.saturating_add(1);
        entry.last_error = Some(son_telemetry::scrub_sensitive_text(&reason.into()));
        entry.last_transition_epoch = now_epoch_secs();
        entry.snapshot(component)
    }

    pub fn reset(&self, component: &str) -> CircuitBreakerSnapshot {
        self.record_success(component)
    }

    pub fn snapshots(&self) -> Vec<CircuitBreakerSnapshot> {
        let map = self.breakers.lock();
        map.iter().map(|(k, v)| v.snapshot(k)).collect()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn breaker_opens_half_opens_and_recovers_while_protecting_non_idempotent_ops() {
        let reg = CircuitBreakerRegistry::new();
        reg.configure(
            "test_svc",
            CircuitBreakerConfig {
                failure_threshold: 2,
                cooldown_ms: 25,
                half_open_max_probes: 1,
            },
        );
        assert_eq!(reg.allow_request("test_svc"), Ok(CircuitState::Closed));
        reg.record_failure("test_svc", OperationErrorClass::Transient, "t1");
        let opened = reg.record_failure("test_svc", OperationErrorClass::Transient, "t2");
        assert_eq!(opened.state, CircuitState::Open);
        assert!(reg.allow_request("test_svc").is_err());

        std::thread::sleep(Duration::from_millis(35));
        assert_eq!(reg.allow_request("test_svc"), Ok(CircuitState::HalfOpen));
        assert!(reg.allow_request("test_svc").is_err());
        let recovered = reg.record_success("test_svc");
        assert_eq!(recovered.state, CircuitState::Closed);

        assert_eq!(
            classify_operation_safety(OperationErrorClass::Transient, false),
            RetrySafety::NeverRetryAutomatically
        );
        assert_eq!(
            classify_operation_safety(OperationErrorClass::Transient, true),
            RetrySafety::SafeToRetry
        );
        assert_eq!(
            classify_operation_safety(OperationErrorClass::Authentication, true),
            RetrySafety::RequiresUserIntervention
        );
    }
}
