//! Adaptive Resource Governor regulating concurrency, batching, polling, and model loads.
//!
//! Role in SON architecture:
//! - Evaluates live CPU, RAM, VRAM, battery/AC state, and active workload counters
//!   against `PerformancePolicyConfig` (`son-config`) to compute `EffectiveRuntimeLimits`.
//! - Consumed by `ModelResourceManager` (`son-models`), `SonOrchestrator` (`son-core`),
//!   and `AutomationEngine` (`son-automation`) to shed background work under pressure
//!   and gate idle-time maintenance (WAL checkpoints, screenshot pruning).
//!
//! Crucial invariants:
//! - In `RuntimeMode::Auto`, running on battery power switches `effective_mode` to
//!   `BatterySaver` when `battery_aware_execution` is enabled.
//! - Pressure throttling (`Elevated` -> `High` -> `Critical`) always overrides mode
//!   settings downward, disabling non-essential heavy model loads and new browser
//!   sessions at `Critical`.

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use son_config::{PerformancePolicyConfig, RuntimeMode};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Hardware & runtime saturation classification governing progressive throttling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResourcePressureState {
    #[default]
    Normal,
    Elevated,
    High,
    Critical,
}

impl ResourcePressureState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Elevated => "elevated",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
}

/// Snapshot of system, GPU, power, and SON runtime saturation fed from existing monitors.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ResourceTelemetrySample {
    pub cpu_percent: f32,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub vram_used_mb: u64,
    pub vram_total_mb: u64,
    pub on_ac_power: bool,
    pub battery_present: bool,
    pub battery_percent: Option<u8>,
    pub process_rss_bytes: u64,
    pub active_model_residency: usize,
    pub active_workflows: usize,
    pub active_inference: usize,
    pub active_browser_sessions: usize,
    pub background_queue_depth: usize,
}

impl ResourceTelemetrySample {
    pub fn ram_used_percent(&self) -> f64 {
        if self.ram_total_bytes == 0 {
            0.0
        } else {
            (self.ram_used_bytes as f64 / self.ram_total_bytes as f64) * 100.0
        }
    }

    pub fn vram_used_percent(&self) -> f64 {
        if self.vram_total_mb == 0 {
            0.0
        } else {
            (self.vram_used_mb as f64 / self.vram_total_mb as f64) * 100.0
        }
    }
}

/// Concrete operational ceilings resolved by the Adaptive Resource Governor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EffectiveRuntimeLimits {
    pub configured_mode: RuntimeMode,
    pub effective_mode: RuntimeMode,
    pub pressure_state: ResourcePressureState,
    pub ram_used_percent: f64,
    pub vram_used_percent: f64,
    pub cpu_percent: f32,
    pub on_ac_power: bool,
    pub battery_percent: Option<u8>,
    pub max_concurrent_workflows: usize,
    pub max_concurrent_inference: usize,
    pub max_concurrent_browser_sessions: usize,
    pub max_background_tasks: usize,
    pub max_embedding_batch_size: usize,
    pub max_retained_screenshots: usize,
    pub background_polling_interval_ms: u64,
    pub telemetry_interval_ms: u64,
    pub defer_nonessential_indexing: bool,
    pub defer_optional_background_work: bool,
    pub allow_new_expensive_model_loads: bool,
    pub allow_new_browser_sessions: bool,
    pub idle_seconds: u64,
    pub idle_maintenance_eligible: bool,
    pub reason: String,
}

/// Central Adaptive Resource Governor coordinating concurrency, polling, batching, and VRAM pressure.
#[derive(Debug)]
pub struct AdaptiveResourceGovernor {
    policy: RwLock<PerformancePolicyConfig>,
    last_sample: RwLock<ResourceTelemetrySample>,
    active_workflows: AtomicUsize,
    active_inference: AtomicUsize,
    active_browser_sessions: AtomicUsize,
    background_queue_depth: AtomicUsize,
    active_model_residency: AtomicUsize,
    last_activity_epoch_ms: AtomicU64,
}

impl Default for AdaptiveResourceGovernor {
    fn default() -> Self {
        Self::new(PerformancePolicyConfig::default())
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl AdaptiveResourceGovernor {
    pub fn new(policy: PerformancePolicyConfig) -> Self {
        Self {
            policy: RwLock::new(policy),
            last_sample: RwLock::new(ResourceTelemetrySample {
                on_ac_power: true,
                ram_total_bytes: 16 * 1024 * 1024 * 1024,
                vram_total_mb: 8188,
                ..Default::default()
            }),
            active_workflows: AtomicUsize::new(0),
            active_inference: AtomicUsize::new(0),
            active_browser_sessions: AtomicUsize::new(0),
            background_queue_depth: AtomicUsize::new(0),
            active_model_residency: AtomicUsize::new(0),
            last_activity_epoch_ms: AtomicU64::new(now_epoch_ms()),
        }
    }

    pub fn policy(&self) -> PerformancePolicyConfig {
        self.policy.read().clone()
    }

    pub fn set_mode(&self, mode: RuntimeMode) -> EffectiveRuntimeLimits {
        self.policy.write().runtime_mode = mode;
        self.record_user_activity();
        self.evaluate_current()
    }

    pub fn record_user_activity(&self) {
        self.last_activity_epoch_ms
            .store(now_epoch_ms(), Ordering::Relaxed);
    }

    pub fn idle_seconds(&self) -> u64 {
        let last = self.last_activity_epoch_ms.load(Ordering::Relaxed);
        now_epoch_ms().saturating_sub(last) / 1000
    }

    pub fn set_active_workflows(&self, count: usize) {
        self.active_workflows.store(count, Ordering::Relaxed);
    }

    pub fn set_active_inference(&self, count: usize) {
        self.active_inference.store(count, Ordering::Relaxed);
    }

    pub fn set_active_browser_sessions(&self, count: usize) {
        self.active_browser_sessions.store(count, Ordering::Relaxed);
    }

    pub fn set_background_queue_depth(&self, count: usize) {
        self.background_queue_depth.store(count, Ordering::Relaxed);
    }

    pub fn set_active_model_residency(&self, count: usize) {
        self.active_model_residency.store(count, Ordering::Relaxed);
    }

    /// Update live telemetry counters, preserving atomic workload gauges tracked separately.
    pub fn update_telemetry(&self, mut sample: ResourceTelemetrySample) -> EffectiveRuntimeLimits {
        sample.active_workflows = self.active_workflows.load(Ordering::Relaxed);
        sample.active_inference = self.active_inference.load(Ordering::Relaxed);
        sample.active_browser_sessions = self.active_browser_sessions.load(Ordering::Relaxed);
        sample.background_queue_depth = self.background_queue_depth.load(Ordering::Relaxed);
        sample.active_model_residency = self.active_model_residency.load(Ordering::Relaxed);
        *self.last_sample.write() = sample;
        self.evaluate_current()
    }

    pub fn latest_sample(&self) -> ResourceTelemetrySample {
        let mut s = self.last_sample.read().clone();
        s.active_workflows = self.active_workflows.load(Ordering::Relaxed);
        s.active_inference = self.active_inference.load(Ordering::Relaxed);
        s.active_browser_sessions = self.active_browser_sessions.load(Ordering::Relaxed);
        s.background_queue_depth = self.background_queue_depth.load(Ordering::Relaxed);
        s.active_model_residency = self.active_model_residency.load(Ordering::Relaxed);
        s
    }

    /// Classify current hardware/queue saturation into `Normal`, `Elevated`, `High`, or `Critical`.
    pub fn classify_pressure(&self, sample: &ResourceTelemetrySample) -> ResourcePressureState {
        let pol = self.policy.read();
        let t = &pol.resource_pressure_thresholds;
        let ram_pct = sample.ram_used_percent();
        let vram_pct = sample.vram_used_percent();
        let cpu_pct = sample.cpu_percent;

        if cpu_pct >= t.critical_cpu_percent
            || ram_pct >= t.critical_ram_percent
            || vram_pct >= t.critical_vram_percent
        {
            ResourcePressureState::Critical
        } else if cpu_pct >= t.high_cpu_percent
            || ram_pct >= t.high_ram_percent
            || vram_pct >= t.high_vram_percent
        {
            ResourcePressureState::High
        } else if cpu_pct >= t.elevated_cpu_percent
            || ram_pct >= t.elevated_ram_percent
            || vram_pct >= t.elevated_vram_percent
            || sample.background_queue_depth >= pol.max_background_tasks.saturating_mul(2)
        {
            ResourcePressureState::Elevated
        } else {
            ResourcePressureState::Normal
        }
    }

    /// Resolve effective runtime mode, pressure state, concurrency ceilings, and idle eligibility.
    pub fn evaluate_current(&self) -> EffectiveRuntimeLimits {
        let sample = self.latest_sample();
        let pol = self.policy.read().clone();
        let pressure = self.classify_pressure(&sample);
        let idle_secs = self.idle_seconds();

        // Step 1: resolve Auto mode from AC/battery state and current pressure.
        let effective_mode = match pol.runtime_mode {
            RuntimeMode::Auto => {
                let low_battery = sample.battery_present
                    && !sample.on_ac_power
                    && sample.battery_percent.is_some_and(|p| p <= 35);
                let on_battery_pressure = pol.battery_aware_execution
                    && sample.battery_present
                    && !sample.on_ac_power
                    && pressure >= ResourcePressureState::Elevated;
                let battery_saver_preferred =
                    pol.battery_aware_execution && sample.battery_present && !sample.on_ac_power;
                if low_battery || on_battery_pressure || battery_saver_preferred {
                    RuntimeMode::BatterySaver
                } else {
                    RuntimeMode::Balanced
                }
            }
            explicit => explicit,
        };

        let mut workflows = pol.max_concurrent_workflows;
        let mut inference = pol.max_concurrent_inference;
        let mut browsers = pol.max_concurrent_browser_sessions;
        let mut bg_tasks = pol.max_background_tasks;
        let mut embed_batch = pol.max_embedding_batch_size;
        let mut poll_ms = pol.background_polling_interval_ms;
        let mut telemetry_ms = 3_000u64;
        let mut defer_indexing = false;
        let mut defer_optional_bg = false;
        let mut allow_heavy_models = true;
        let mut allow_browsers = true;

        // Step 2: compute baseline limits from the resolved runtime mode.
        match effective_mode {
            RuntimeMode::Performance => {
                if pressure == ResourcePressureState::Normal {
                    workflows = (workflows + 1).min(4);
                    inference = inference.max(1);
                    bg_tasks = (bg_tasks + 2).min(8);
                    embed_batch = (embed_batch * 2).min(32);
                    poll_ms = (poll_ms / 2).max(1_000);
                    telemetry_ms = 2_000;
                }
            }
            RuntimeMode::Balanced => {
                telemetry_ms = 4_000;
            }
            RuntimeMode::BatterySaver => {
                workflows = 1;
                inference = 1;
                browsers = 1;
                bg_tasks = 1;
                embed_batch = (embed_batch / 2).clamp(2, 8);
                poll_ms = poll_ms.saturating_mul(3).clamp(10_000, 60_000);
                telemetry_ms = 8_000;
                defer_indexing = true;
                defer_optional_bg = true;
            }
            RuntimeMode::Auto => {}
        }

        // Progressive safety throttling under measured CPU / RAM / VRAM pressure
        match pressure {
            ResourcePressureState::Normal => {}
            ResourcePressureState::Elevated => {
                bg_tasks = (bg_tasks / 2).max(1);
                embed_batch = (embed_batch / 2).max(2);
                poll_ms = poll_ms.max(8_000);
                telemetry_ms = telemetry_ms.max(5_000);
                defer_optional_bg = true;
            }
            ResourcePressureState::High => {
                workflows = 1;
                inference = 1;
                browsers = 1;
                bg_tasks = 1;
                embed_batch = embed_batch.min(4);
                poll_ms = poll_ms.max(15_000);
                telemetry_ms = telemetry_ms.max(8_000);
                defer_indexing = true;
                defer_optional_bg = true;
            }
            ResourcePressureState::Critical => {
                workflows = 1;
                inference = 1;
                browsers = 0;
                bg_tasks = 0;
                embed_batch = 2;
                poll_ms = poll_ms.max(30_000);
                telemetry_ms = 10_000;
                defer_indexing = true;
                defer_optional_bg = true;
                allow_heavy_models = false;
                allow_browsers = false;
            }
        }

        // Idle maintenance runs only when user has been inactive past threshold, no foreground
        // workflows/inference are active, and hardware pressure is below High.
        let idle_maintenance_eligible = pol.idle_maintenance_policy.checkpoint_wal_on_idle
            && idle_secs >= pol.idle_maintenance_policy.idle_threshold_secs
            && sample.active_workflows == 0
            && sample.active_inference == 0
            && pressure < ResourcePressureState::High;

        let reason = format!(
            "configured={}, effective={}, pressure={}, cpu={:.1}%, ram={:.1}%, vram={:.1}%, ac={}",
            pol.runtime_mode.as_str(),
            effective_mode.as_str(),
            pressure.as_str(),
            sample.cpu_percent,
            sample.ram_used_percent(),
            sample.vram_used_percent(),
            sample.on_ac_power
        );

        EffectiveRuntimeLimits {
            configured_mode: pol.runtime_mode,
            effective_mode,
            pressure_state: pressure,
            ram_used_percent: (sample.ram_used_percent() * 10.0).round() / 10.0,
            vram_used_percent: (sample.vram_used_percent() * 10.0).round() / 10.0,
            cpu_percent: (sample.cpu_percent * 10.0).round() / 10.0,
            on_ac_power: sample.on_ac_power,
            battery_percent: sample.battery_percent,
            max_concurrent_workflows: workflows,
            max_concurrent_inference: inference,
            max_concurrent_browser_sessions: browsers,
            max_background_tasks: bg_tasks,
            max_embedding_batch_size: embed_batch,
            max_retained_screenshots: pol.max_retained_screenshots,
            background_polling_interval_ms: poll_ms,
            telemetry_interval_ms: telemetry_ms,
            defer_nonessential_indexing: defer_indexing,
            defer_optional_background_work: defer_optional_bg,
            allow_new_expensive_model_loads: allow_heavy_models,
            allow_new_browser_sessions: allow_browsers,
            idle_seconds: idle_secs,
            idle_maintenance_eligible,
            reason,
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn auto_mode_switches_to_battery_saver_on_battery_and_throttles_pressure() {
        let gov = AdaptiveResourceGovernor::default();
        let ac_norm = gov.update_telemetry(ResourceTelemetrySample {
            cpu_percent: 18.0,
            ram_used_bytes: 6 * 1024 * 1024 * 1024,
            ram_total_bytes: 16 * 1024 * 1024 * 1024,
            vram_used_mb: 1024,
            vram_total_mb: 8188,
            on_ac_power: true,
            battery_present: true,
            battery_percent: Some(90),
            ..Default::default()
        });
        assert_eq!(ac_norm.effective_mode, RuntimeMode::Balanced);
        assert_eq!(ac_norm.pressure_state, ResourcePressureState::Normal);
        assert!(ac_norm.allow_new_expensive_model_loads);

        let battery = gov.update_telemetry(ResourceTelemetrySample {
            cpu_percent: 20.0,
            ram_used_bytes: 6 * 1024 * 1024 * 1024,
            ram_total_bytes: 16 * 1024 * 1024 * 1024,
            on_ac_power: false,
            battery_present: true,
            battery_percent: Some(30),
            ..Default::default()
        });
        assert_eq!(battery.effective_mode, RuntimeMode::BatterySaver);
        assert!(battery.defer_nonessential_indexing);
        assert!(battery.background_polling_interval_ms >= 10_000);

        let critical = gov.update_telemetry(ResourceTelemetrySample {
            cpu_percent: 96.0,
            ram_used_bytes: 15 * 1024 * 1024 * 1024,
            ram_total_bytes: 16 * 1024 * 1024 * 1024,
            vram_used_mb: 7900,
            vram_total_mb: 8188,
            on_ac_power: true,
            ..Default::default()
        });
        assert_eq!(critical.pressure_state, ResourcePressureState::Critical);
        assert!(!critical.allow_new_expensive_model_loads);
        assert!(!critical.allow_new_browser_sessions);
        assert_eq!(critical.max_background_tasks, 0);
    }

    #[test]
    fn explicit_mode_transitions_apply_immediately() {
        let gov = AdaptiveResourceGovernor::default();
        let perf = gov.set_mode(RuntimeMode::Performance);
        assert_eq!(perf.configured_mode, RuntimeMode::Performance);
        assert_eq!(perf.effective_mode, RuntimeMode::Performance);
        assert_eq!(perf.telemetry_interval_ms, 2_000);

        let saver = gov.set_mode(RuntimeMode::BatterySaver);
        assert_eq!(saver.configured_mode, RuntimeMode::BatterySaver);
        assert_eq!(saver.effective_mode, RuntimeMode::BatterySaver);
        assert!(saver.defer_optional_background_work);
    }
}
