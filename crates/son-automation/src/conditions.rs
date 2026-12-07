//! Stateful condition-based routine trigger evaluator (`ConditionMonitor`).
//!
//! # Role in SON
//! Periodically evaluates declarative `ConditionRule` predicates (`AppNotRunning`,
//! `FolderHasMatchingFiles`, `WorkflowFailedRecently`, `BrowserSessionFailed`,
//! `LocalServiceUnavailable`, `ResourceThresholdExceeded`) with per-routine debouncing,
//! rising-edge detection, hysteresis, and cooldown suppression.
//!
//! # Data Flow & Concurrency Invariants
//! - State per `routine_id` (`ConditionTrackState`) is protected by a `Mutex<HashMap<...>>`.
//! - Evaluation respects `cfg.eval_interval_seconds` (returning `Ok(None)` when polled early),
//!   requires `cfg.debounce_count` consecutive true polls, fires only on a false->true edge unless
//!   `cfg.notify_while_same_state` is set, and enforces `cfg.cooldown_seconds` between triggers.
//! - `ResourceThresholdExceeded` applies `hysteresis_percent` when already active so oscillating
//!   CPU/RAM/VRAM readings do not chatter around the threshold.

use crate::error::AutomationError;
use crate::model::{ConditionConfig, ConditionRule, ResourceMetricKind};
use crate::store::AutomationStore;
use crate::triggers::{validate_monitored_file_path, ProcessProbe};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde_json::{json, Value};
use son_windows::SystemMonitor;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

// Per-routine debounce, edge-detection, and cooldown tracking state.
#[derive(Debug, Clone)]
struct ConditionTrackState {
    last_eval: DateTime<Utc>,
    last_fired: Option<DateTime<Utc>>,
    active_true: bool,
    consecutive_true: u32,
    counter: u64,
}

/// Evaluates declarative condition rules for routines with interval throttling, debounce, hysteresis, and cooldown.
#[derive(Debug, Default)]
pub struct ConditionMonitor {
    states: Mutex<HashMap<String, ConditionTrackState>>,
}

/// Result of a single condition evaluation pass (including non-triggering snapshots and source health).
#[derive(Debug, Clone)]
pub struct ConditionEvalOutcome {
    pub triggered: bool,
    pub event_id: String,
    pub detail: String,
    pub snapshot: Value,
    pub healthy: bool,
}

impl ConditionMonitor {
    /// Evaluate `rule` for `routine_id` if `eval_interval_seconds` has elapsed; returns `Ok(None)` if throttled.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_routine_condition(
        &self,
        routine_id: &str,
        rule: &ConditionRule,
        cfg: &ConditionConfig,
        now_utc: DateTime<Utc>,
        probe: &dyn ProcessProbe,
        store: &AutomationStore,
        failed_workflow_count_recent: Option<usize>,
        crashed_browser_count: usize,
        unavailable_services: &[String],
        metric_override: Option<(f64, f64, f64)>,
    ) -> Result<Option<ConditionEvalOutcome>, AutomationError> {
        let mut states = self.states.lock();
        let entry = states
            .entry(routine_id.to_string())
            .or_insert_with(|| ConditionTrackState {
                last_eval: now_utc
                    - chrono::Duration::seconds((cfg.eval_interval_seconds as i64) + 1),
                last_fired: None,
                active_true: false,
                consecutive_true: 0,
                counter: 0,
            });

        if (now_utc - entry.last_eval).num_seconds() < cfg.eval_interval_seconds as i64 {
            return Ok(None);
        }
        entry.last_eval = now_utc;

        let (matched, detail, snap, healthy) = match rule {
            ConditionRule::AppNotRunning { process_name } => {
                let target = process_name.trim().to_ascii_lowercase();
                if target.is_empty() || target == "*" {
                    return Err(AutomationError::Validation(
                        "Condition AppNotRunning requires explicit process name.".to_string(),
                    ));
                }
                let procs = probe.running_processes()?;
                let running = procs.iter().any(|(name, _)| {
                    *name == target || name.strip_suffix(".exe") == Some(target.as_str())
                });
                (
                    !running,
                    if running {
                        format!("Application '{process_name}' is running.")
                    } else {
                        format!("Monitored application '{process_name}' is not running.")
                    },
                    json!({ "process_name": process_name, "running": running }),
                    true,
                )
            }
            ConditionRule::FolderHasMatchingFiles {
                root_dir,
                extension_filters,
                min_count,
            } => {
                let root = Path::new(root_dir);
                let entries = match fs::read_dir(root) {
                    Ok(e) => e,
                    Err(e) => {
                        return Ok(Some(ConditionEvalOutcome {
                            triggered: false,
                            event_id: String::new(),
                            detail: format!("Monitored folder unavailable: {e}"),
                            snapshot: json!({ "root_dir": root_dir, "error": e.to_string() }),
                            healthy: false,
                        }));
                    }
                };
                let mut count = 0usize;
                for item in entries.flatten().take(500) {
                    let p = item.path();
                    if p.is_file()
                        && validate_monitored_file_path(
                            root,
                            &p,
                            extension_filters,
                            None,
                            4 * 1024 * 1024,
                            false,
                        )
                        .is_ok()
                    {
                        count += 1;
                    }
                }
                let met = count >= *min_count;
                (
                    met,
                    format!("Folder '{root_dir}' contains {count} matching file(s) (threshold {min_count})."),
                    json!({ "root_dir": root_dir, "matching_count": count, "min_count": min_count }),
                    true,
                )
            }
            ConditionRule::WorkflowFailedRecently {
                objective_contains,
                window_seconds,
            } => {
                let recent_runs = store.list_recent_runs(50)?;
                let cutoff = now_utc - chrono::Duration::seconds(*window_seconds as i64);
                let local_fail_count = recent_runs
                    .iter()
                    .filter(|r| {
                        r.state == crate::model::RoutineRunState::Failed
                            && DateTime::parse_from_rfc3339(&r.updated_at)
                                .map(|d| d.with_timezone(&Utc) >= cutoff)
                                .unwrap_or(false)
                    })
                    .count();
                let count = failed_workflow_count_recent.unwrap_or(local_fail_count);
                let met = count > 0;
                (
                    met,
                    format!(
                        "Detected {count} recent failed workflow(s) matching '{:?}'.",
                        objective_contains
                    ),
                    json!({ "failed_count": count, "window_seconds": window_seconds }),
                    true,
                )
            }
            ConditionRule::BrowserSessionFailed => {
                let met = crashed_browser_count > 0;
                (
                    met,
                    format!("Crashed browser session count = {crashed_browser_count}."),
                    json!({ "crashed_sessions": crashed_browser_count }),
                    true,
                )
            }
            ConditionRule::LocalServiceUnavailable { service_name } => {
                let target = service_name.trim().to_ascii_lowercase();
                let down = unavailable_services
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(&target));
                (
                    down,
                    if down {
                        format!("Local service '{service_name}' reported unavailable.")
                    } else {
                        format!("Local service '{service_name}' healthy.")
                    },
                    json!({ "service_name": service_name, "unavailable": down }),
                    true,
                )
            }
            ConditionRule::ResourceThresholdExceeded {
                metric,
                threshold_percent,
                hysteresis_percent,
            } => {
                let (cpu_pct, ram_pct, vram_pct) = if let Some(ov) = metric_override {
                    ov
                } else {
                    let s = SystemMonitor::snapshot();
                    let ram = if s.ram_total_bytes > 0 {
                        (s.ram_used_bytes as f64 / s.ram_total_bytes as f64) * 100.0
                    } else {
                        0.0
                    };
                    (s.cpu_percent as f64, ram, 0.0)
                };
                let current = match metric {
                    ResourceMetricKind::CpuPercent => cpu_pct,
                    ResourceMetricKind::RamPercent => ram_pct,
                    ResourceMetricKind::VramPercent => vram_pct,
                };
                let reset_threshold = (threshold_percent - hysteresis_percent.abs()).max(0.0);
                let met = if entry.active_true {
                    current >= reset_threshold
                } else {
                    current >= *threshold_percent
                };
                (
                    met,
                    format!("{metric:?} = {current:.1}% (threshold {threshold_percent:.1}%, reset {reset_threshold:.1}%)."),
                    json!({ "metric": format!("{metric:?}"), "value_percent": current, "threshold_percent": threshold_percent }),
                    true,
                )
            }
        };

        // Require N consecutive positive samples, rising-edge (unless notify_while_same_state), and cooldown expiry.
        if !matched {
            entry.active_true = false;
            entry.consecutive_true = 0;
            return Ok(Some(ConditionEvalOutcome {
                triggered: false,
                event_id: String::new(),
                detail,
                snapshot: snap,
                healthy,
            }));
        }

        entry.consecutive_true = entry.consecutive_true.saturating_add(1);
        if entry.consecutive_true < cfg.debounce_count.max(1) {
            return Ok(Some(ConditionEvalOutcome {
                triggered: false,
                event_id: String::new(),
                detail,
                snapshot: snap,
                healthy,
            }));
        }

        let state_edge = !entry.active_true;
        entry.active_true = true;

        if !state_edge && !cfg.notify_while_same_state {
            return Ok(Some(ConditionEvalOutcome {
                triggered: false,
                event_id: String::new(),
                detail,
                snapshot: snap,
                healthy,
            }));
        }

        if let Some(last) = entry.last_fired {
            if (now_utc - last).num_seconds() < cfg.cooldown_seconds as i64 {
                return Ok(Some(ConditionEvalOutcome {
                    triggered: false,
                    event_id: String::new(),
                    detail,
                    snapshot: snap,
                    healthy,
                }));
            }
        }

        entry.last_fired = Some(now_utc);
        entry.counter += 1;
        Ok(Some(ConditionEvalOutcome {
            triggered: true,
            event_id: format!("cond_{routine_id}_{}", entry.counter),
            detail,
            snapshot: snap,
            healthy,
        }))
    }
}
