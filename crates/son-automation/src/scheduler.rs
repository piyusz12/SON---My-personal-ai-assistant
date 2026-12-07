//! Timezone-aware, DST-safe routine scheduling and bounded missed-run reconciliation.
//!
//! # Role in SON
//! Provides deterministic time abstractions (`TimeSource`, `SystemTimeSource`, `MockClock`),
//! Windows-to-IANA timezone resolution (`resolve_timezone`), trigger validation (`validate_trigger`),
//! next-occurrence calculation (`compute_next_run`), and restart/missed-run reconciliation
//! (`reconcile_schedule_due`).
//!
//! # Scheduling & DST Invariants
//! - Calendar triggers store wall-clock `hour:minute` + IANA `Tz` rather than fixed UTC offsets
//!   so recurring schedules stay anchored to local time across DST transitions.
//! - Ambiguous fall-back hours honor `DstAmbiguousPolicy`; nonexistent spring-forward hours honor
//!   `DstNonexistentPolicy` (scanning up to 180 minutes forward when `ShiftForward` is set).
//! - Missed-run catch-up is strictly bounded (`MAX_BOUNDED_CATCHUP = 5`, scan loop capped at
//!   1000 ticks) so long offline periods never unleash an unbounded storm of stale runs.

use crate::error::AutomationError;
use crate::model::{
    BackgroundRoutineRecord, DstAmbiguousPolicy, DstNonexistentPolicy, MissedRunPolicy,
    TriggerDefinition,
};
use chrono::{
    DateTime, Datelike, Duration as ChronoDuration, MappedLocalTime, NaiveDate, NaiveDateTime,
    NaiveTime, TimeZone, Utc,
};
use chrono_tz::Tz;
use parking_lot::Mutex;
use std::fmt::Debug;

/// Hard upper limit on catch-up runs fired after downtime when `MissedRunPolicy::BoundedCatchUp` is used.
pub const MAX_BOUNDED_CATCHUP: u32 = 5;

/// Abstraction over wall-clock UTC time, allowing deterministic simulation via `MockClock`.
pub trait TimeSource: Send + Sync + Debug {
    fn now_utc(&self) -> DateTime<Utc>;
}

/// Production `TimeSource` backed by `chrono::Utc::now()`.
#[derive(Debug, Default)]
pub struct SystemTimeSource;

impl TimeSource for SystemTimeSource {
    fn now_utc(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// Deterministic mutable clock used in tests and schedule simulations.
#[derive(Debug)]
pub struct MockClock {
    now: Mutex<DateTime<Utc>>,
}

impl MockClock {
    pub fn new(initial: DateTime<Utc>) -> Self {
        Self {
            now: Mutex::new(initial),
        }
    }

    pub fn set(&self, dt: DateTime<Utc>) {
        *self.now.lock() = dt;
    }

    pub fn advance(&self, delta: ChronoDuration) {
        let mut g = self.now.lock();
        *g += delta;
    }
}

impl TimeSource for MockClock {
    fn now_utc(&self) -> DateTime<Utc> {
        *self.now.lock()
    }
}

pub fn host_iana_timezone() -> String {
    iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_string())
}

/// Map common Windows timezone display names to canonical IANA `Tz` identifiers.
pub fn windows_tz_to_iana(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "utc" | "coordinated universal time" => Some("UTC"),
        "india standard time" | "ist" => Some("Asia/Kolkata"),
        "eastern standard time" => Some("America/New_York"),
        "central standard time" => Some("America/Chicago"),
        "mountain standard time" => Some("America/Denver"),
        "pacific standard time" => Some("America/Los_Angeles"),
        "gmt standard time" => Some("Europe/London"),
        "central european standard time" | "w. europe standard time" => Some("Europe/Berlin"),
        "tokyo standard time" => Some("Asia/Tokyo"),
        "singapore standard time" => Some("Asia/Singapore"),
        "aus eastern standard time" => Some("Australia/Sydney"),
        _ => None,
    }
}

/// Resolve `"Local"`, a Windows timezone name, or an IANA identifier into `(Tz, canonical_name, note)`.
pub fn resolve_timezone(raw: &str) -> Result<(Tz, String, String), AutomationError> {
    let trimmed = raw.trim();
    let candidate = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("local") {
        host_iana_timezone()
    } else if let Some(mapped) = windows_tz_to_iana(trimmed) {
        mapped.to_string()
    } else {
        trimmed.to_string()
    };

    let tz: Tz = candidate.parse().map_err(|_| {
        AutomationError::Schedule(format!(
            "Unsupported or invalid timezone identifier '{raw}' (resolved candidate '{candidate}')."
        ))
    })?;

    let note = format!(
        "Timezone: {candidate} (requested '{raw}'). Ambiguous DST -> configurable; Nonexistent DST -> configurable."
    );
    Ok((tz, candidate, note))
}

/// Convert a wall-clock `NaiveDateTime` in `tz` to UTC while applying explicit DST ambiguity/gap policies.
pub fn resolve_local_datetime(
    tz: Tz,
    ndt: NaiveDateTime,
    ambiguous_policy: DstAmbiguousPolicy,
    nonexistent_policy: DstNonexistentPolicy,
) -> (Option<DateTime<Utc>>, Option<String>) {
    match tz.from_local_datetime(&ndt) {
        MappedLocalTime::Single(dt) => (Some(dt.with_timezone(&Utc)), None),
        MappedLocalTime::Ambiguous(early, late) => match ambiguous_policy {
            DstAmbiguousPolicy::RunFirstOccurrence => (
                Some(early.with_timezone(&Utc)),
                Some("DST fall-back ambiguous local time: selected first occurrence.".to_string()),
            ),
            DstAmbiguousPolicy::RunSecondOccurrence => (
                Some(late.with_timezone(&Utc)),
                Some("DST fall-back ambiguous local time: selected second occurrence.".to_string()),
            ),
            DstAmbiguousPolicy::SkipAmbiguous => (
                None,
                Some("DST fall-back ambiguous local time: skipped by policy.".to_string()),
            ),
        },
        MappedLocalTime::None => match nonexistent_policy {
            DstNonexistentPolicy::ShiftForward => {
                for mins in 1..=180 {
                    let shifted = ndt + ChronoDuration::minutes(mins);
                    if let MappedLocalTime::Single(dt) = tz.from_local_datetime(&shifted) {
                        return (
                            Some(dt.with_timezone(&Utc)),
                            Some(format!(
                                "DST spring-forward nonexistent local time shifted forward by {mins}m to {}.",
                                dt.format("%H:%M")
                            )),
                        );
                    }
                    if let MappedLocalTime::Ambiguous(early, _) = tz.from_local_datetime(&shifted) {
                        return (
                            Some(early.with_timezone(&Utc)),
                            Some(format!("DST nonexistent time shifted forward by {mins}m.")),
                        );
                    }
                }
                (
                    None,
                    Some("DST gap exceeded 180 minutes; skipped.".to_string()),
                )
            }
            DstNonexistentPolicy::SkipOccurrence => (
                None,
                Some("DST spring-forward nonexistent local time: skipped by policy.".to_string()),
            ),
        },
    }
}

pub fn describe_dst_behavior(trigger: &TriggerDefinition, tz_name: &str) -> String {
    match trigger {
        TriggerDefinition::Calendar {
            dst_ambiguous,
            dst_nonexistent,
            ..
        } => {
            let amb = match dst_ambiguous {
                DstAmbiguousPolicy::RunFirstOccurrence => "run first occurrence",
                DstAmbiguousPolicy::RunSecondOccurrence => "run second occurrence",
                DstAmbiguousPolicy::SkipAmbiguous => "skip ambiguous hour",
            };
            let non = match dst_nonexistent {
                DstNonexistentPolicy::ShiftForward => "shift forward to first valid instant",
                DstNonexistentPolicy::SkipOccurrence => "skip missing spring-forward hour",
            };
            format!("TZ {tz_name}: ambiguous={amb}; nonexistent={non}")
        }
        _ => format!("TZ {tz_name}: UTC-anchored execution"),
    }
}

/// Validate trigger syntax, bounds (e.g., no wildcard process names, recursion depth <= 3), and timezone.
pub fn validate_trigger(
    trigger: &TriggerDefinition,
    timezone: &str,
) -> Result<(), AutomationError> {
    let (_tz, _, _) = resolve_timezone(timezone)?;
    match trigger {
        TriggerDefinition::OneTime { run_at_utc, .. } => {
            DateTime::parse_from_rfc3339(run_at_utc).map_err(|e| {
                AutomationError::Schedule(format!("Invalid one-time timestamp '{run_at_utc}': {e}"))
            })?;
        }
        TriggerDefinition::Interval {
            every_minutes,
            start_at_utc,
            end_at_utc,
        } => {
            if *every_minutes == 0 {
                return Err(AutomationError::Schedule(
                    "Interval schedule must be at least 1 minute.".to_string(),
                ));
            }
            let start = start_at_utc
                .as_deref()
                .map(DateTime::parse_from_rfc3339)
                .transpose()
                .map_err(|e| AutomationError::Schedule(format!("Invalid start_at_utc: {e}")))?;
            let end = end_at_utc
                .as_deref()
                .map(DateTime::parse_from_rfc3339)
                .transpose()
                .map_err(|e| AutomationError::Schedule(format!("Invalid end_at_utc: {e}")))?;
            if let (Some(s), Some(e)) = (start, end) {
                if e <= s {
                    return Err(AutomationError::Schedule(
                        "Interval end_at_utc must be after start_at_utc.".to_string(),
                    ));
                }
            }
        }
        TriggerDefinition::Calendar {
            hour,
            minute,
            weekdays,
            weekly_interval,
            start_date,
            end_date,
            ..
        } => {
            if *hour > 23 || *minute > 59 {
                return Err(AutomationError::Schedule(format!(
                    "Invalid calendar time {hour:02}:{minute:02}"
                )));
            }
            if *weekly_interval == 0 {
                return Err(AutomationError::Schedule(
                    "weekly_interval must be >= 1.".to_string(),
                ));
            }
            for &wd in weekdays {
                if !(1..=7).contains(&wd) {
                    return Err(AutomationError::Schedule(format!(
                        "Invalid weekday {wd}; expected 1 (Mon)..=7 (Sun)."
                    )));
                }
            }
            let s = start_date
                .as_deref()
                .map(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d"))
                .transpose()
                .map_err(|e| AutomationError::Schedule(format!("Invalid start_date: {e}")))?;
            let e = end_date
                .as_deref()
                .map(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d"))
                .transpose()
                .map_err(|e| AutomationError::Schedule(format!("Invalid end_date: {e}")))?;
            if let (Some(sd), Some(ed)) = (s, e) {
                if ed < sd {
                    return Err(AutomationError::Schedule(
                        "Calendar end_date must be >= start_date.".to_string(),
                    ));
                }
            }
        }
        TriggerDefinition::Filesystem {
            root_dir,
            debounce_ms,
            max_file_size_bytes,
            ..
        } => {
            if root_dir.trim().is_empty() {
                return Err(AutomationError::Validation(
                    "Filesystem trigger requires an explicit non-empty root_dir.".to_string(),
                ));
            }
            if *debounce_ms > 60_000 {
                return Err(AutomationError::Validation(
                    "debounce_ms must not exceed 60000.".to_string(),
                ));
            }
            if *max_file_size_bytes == 0 || *max_file_size_bytes > 100 * 1024 * 1024 {
                return Err(AutomationError::Validation(
                    "max_file_size_bytes must be between 1 byte and 100 MiB.".to_string(),
                ));
            }
        }
        TriggerDefinition::Process { process_names, .. } => {
            if process_names.is_empty()
                || process_names
                    .iter()
                    .any(|p| p.trim().is_empty() || p.trim() == "*")
            {
                return Err(AutomationError::Validation(
                    "Process trigger requires explicit process names (wildcard monitoring is prohibited)."
                        .to_string(),
                ));
            }
        }
        TriggerDefinition::InternalEvent {
            event_types,
            max_recursion_depth,
            ..
        } => {
            if event_types.is_empty() {
                return Err(AutomationError::Validation(
                    "InternalEvent trigger requires at least one event_type.".to_string(),
                ));
            }
            if *max_recursion_depth > 3 {
                return Err(AutomationError::Validation(
                    "max_recursion_depth must not exceed 3.".to_string(),
                ));
            }
        }
        TriggerDefinition::Condition { config, .. } => {
            if config.eval_interval_seconds < 5 {
                return Err(AutomationError::Validation(
                    "Condition evaluation interval must be at least 5 seconds.".to_string(),
                ));
            }
        }
        TriggerDefinition::Manual => {}
    }
    Ok(())
}

/// Compute the initial or next scheduled UTC timestamp strictly `> after_utc` (or `>= after_utc` if `inclusive`).
pub fn compute_next_run(
    trigger: &TriggerDefinition,
    timezone: &str,
    anchor_created_utc: DateTime<Utc>,
    after_utc: DateTime<Utc>,
    inclusive: bool,
) -> Result<(Option<DateTime<Utc>>, Option<String>), AutomationError> {
    let (tz, _, _) = resolve_timezone(timezone)?;
    match trigger {
        TriggerDefinition::OneTime {
            run_at_utc,
            executed,
        } => {
            if *executed {
                return Ok((None, None));
            }
            let dt = DateTime::parse_from_rfc3339(run_at_utc)
                .map_err(|e| AutomationError::Schedule(e.to_string()))?
                .with_timezone(&Utc);
            if dt > after_utc || (inclusive && dt == after_utc) {
                Ok((Some(dt), None))
            } else {
                Ok((None, None))
            }
        }
        TriggerDefinition::Interval {
            every_minutes,
            start_at_utc,
            end_at_utc,
        } => {
            let step_secs = (*every_minutes as i64).max(1) * 60;
            let anchor = match start_at_utc {
                Some(s) => DateTime::parse_from_rfc3339(s)
                    .map_err(|e| AutomationError::Schedule(e.to_string()))?
                    .with_timezone(&Utc),
                None => anchor_created_utc,
            };
            let end = end_at_utc
                .as_deref()
                .map(DateTime::parse_from_rfc3339)
                .transpose()
                .map_err(|e| AutomationError::Schedule(e.to_string()))?
                .map(|d| d.with_timezone(&Utc));

            let candidate = if after_utc < anchor {
                anchor
            } else {
                let elapsed = (after_utc - anchor).num_seconds();
                let steps = if inclusive && elapsed % step_secs == 0 {
                    elapsed / step_secs
                } else {
                    (elapsed / step_secs) + 1
                };
                anchor + ChronoDuration::seconds(steps * step_secs)
            };

            if let Some(end_dt) = end {
                if candidate > end_dt {
                    return Ok((None, None));
                }
            }
            Ok((Some(candidate), None))
        }
        TriggerDefinition::Calendar {
            hour,
            minute,
            weekdays,
            weekly_interval,
            start_date,
            end_date,
            dst_ambiguous,
            dst_nonexistent,
        } => {
            let target_time = NaiveTime::from_hms_opt(*hour as u32, *minute as u32, 0)
                .ok_or_else(|| AutomationError::Schedule("Invalid time".to_string()))?;
            let start_d = start_date
                .as_deref()
                .map(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d"))
                .transpose()
                .map_err(|e| AutomationError::Schedule(e.to_string()))?;
            let end_d = end_date
                .as_deref()
                .map(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d"))
                .transpose()
                .map_err(|e| AutomationError::Schedule(e.to_string()))?;

            let week_anchor =
                start_d.unwrap_or_else(|| anchor_created_utc.with_timezone(&tz).date_naive());
            let after_local_date = after_utc.with_timezone(&tz).date_naive();
            let first_date = start_d.map_or(after_local_date, |sd| sd.max(after_local_date));

            // Search up to 400 days forward to cover sparse weekly intervals or leap/DST boundaries.
            for offset in 0..=400 {
                let Some(day) = first_date.checked_add_days(chrono::Days::new(offset)) else {
                    break;
                };
                if let Some(ed) = end_d {
                    if day > ed {
                        break;
                    }
                }
                if !weekdays.is_empty() {
                    let wd = day.weekday().number_from_monday() as u8;
                    if !weekdays.contains(&wd) {
                        continue;
                    }
                }
                if *weekly_interval > 1 {
                    let week_diff = (day - week_anchor).num_weeks();
                    if week_diff < 0 || !(week_diff as u32).is_multiple_of(*weekly_interval) {
                        continue;
                    }
                }
                let ndt = NaiveDateTime::new(day, target_time);
                let (resolved_opt, note_opt) =
                    resolve_local_datetime(tz, ndt, *dst_ambiguous, *dst_nonexistent);
                if let Some(cand) = resolved_opt {
                    if cand > after_utc || (inclusive && cand == after_utc) {
                        return Ok((Some(cand), note_opt));
                    }
                }
            }
            Ok((None, None))
        }
        _ => Ok((None, None)),
    }
}

/// Due occurrences, skipped-run count, and updated `next_run_at_utc` computed by `reconcile_schedule_due`.
#[derive(Debug, Clone)]
pub struct ReconcileOutcome {
    pub due_timestamps_utc: Vec<DateTime<Utc>>,
    pub skipped_missed_count: u32,
    pub next_run_at_utc: Option<DateTime<Utc>>,
    pub dst_note: Option<String>,
}

/// Evaluate scheduled occurrences up to `now_utc`, enforcing missed-run bounds cleanly.
pub fn reconcile_schedule_due(
    routine: &BackgroundRoutineRecord,
    now_utc: DateTime<Utc>,
    after_restart: bool,
) -> Result<ReconcileOutcome, AutomationError> {
    if !routine.enabled {
        return Ok(ReconcileOutcome {
            due_timestamps_utc: vec![],
            skipped_missed_count: 0,
            next_run_at_utc: routine
                .next_run_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.with_timezone(&Utc)),
            dst_note: None,
        });
    }

    let created = DateTime::parse_from_rfc3339(&routine.created_at)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(now_utc);

    let Some(next_str) = routine.next_run_at.as_deref() else {
        // One-time trigger that may not yet have run vs non-time triggers
        if let TriggerDefinition::OneTime {
            run_at_utc,
            executed,
        } = &routine.trigger
        {
            if !executed {
                let target = DateTime::parse_from_rfc3339(run_at_utc)
                    .map_err(|e| AutomationError::Schedule(e.to_string()))?
                    .with_timezone(&Utc);
                if target <= now_utc {
                    return match routine.missed_run_policy {
                        MissedRunPolicy::Skip
                            if (now_utc - target) > ChronoDuration::seconds(60) =>
                        {
                            Ok(ReconcileOutcome {
                                due_timestamps_utc: vec![],
                                skipped_missed_count: 1,
                                next_run_at_utc: None,
                                dst_note: None,
                            })
                        }
                        _ => Ok(ReconcileOutcome {
                            due_timestamps_utc: vec![target],
                            skipped_missed_count: 0,
                            next_run_at_utc: None,
                            dst_note: None,
                        }),
                    };
                }
                return Ok(ReconcileOutcome {
                    due_timestamps_utc: vec![],
                    skipped_missed_count: 0,
                    next_run_at_utc: Some(target),
                    dst_note: None,
                });
            }
        }
        return Ok(ReconcileOutcome {
            due_timestamps_utc: vec![],
            skipped_missed_count: 0,
            next_run_at_utc: None,
            dst_note: None,
        });
    };

    let mut cursor = DateTime::parse_from_rfc3339(next_str)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| AutomationError::Schedule(e.to_string()))?;

    if cursor > now_utc {
        return Ok(ReconcileOutcome {
            due_timestamps_utc: vec![],
            skipped_missed_count: 0,
            next_run_at_utc: Some(cursor),
            dst_note: None,
        });
    }

    // Collect all occurrences `<= now_utc`, hard-capped at 1000 iterations for safety.
    let mut missed_all: Vec<DateTime<Utc>> = Vec::new();
    let mut last_dst_note: Option<String> = None;
    for _ in 0..1000 {
        if cursor > now_utc {
            break;
        }
        missed_all.push(cursor);
        let (next_opt, note) =
            compute_next_run(&routine.trigger, &routine.timezone, created, cursor, false)?;
        if note.is_some() {
            last_dst_note = note;
        }
        match next_opt {
            Some(nxt) if nxt > cursor => cursor = nxt,
            _ => {
                // One-time or ended schedule
                break;
            }
        }
    }

    let (future_next, note2) =
        compute_next_run(&routine.trigger, &routine.timezone, created, now_utc, false)?;
    if note2.is_some() {
        last_dst_note = note2;
    }

    if missed_all.is_empty() {
        return Ok(ReconcileOutcome {
            due_timestamps_utc: vec![],
            skipped_missed_count: 0,
            next_run_at_utc: future_next,
            dst_note: last_dst_note,
        });
    }

    let total_due = missed_all.len();
    let stale_missed =
        after_restart || (total_due > 1) || (now_utc - missed_all[0]) > ChronoDuration::seconds(60);

    let (fire, skipped): (Vec<DateTime<Utc>>, u32) = match routine.missed_run_policy {
        MissedRunPolicy::Skip => {
            if stale_missed && after_restart {
                (vec![], total_due as u32)
            } else if stale_missed && total_due > 1 {
                // Skip older stale ticks, fire latest only if within 60s
                let last = *missed_all.last().unwrap_or(&now_utc);
                if (now_utc - last) <= ChronoDuration::seconds(60) {
                    (vec![last], (total_due - 1) as u32)
                } else {
                    (vec![], total_due as u32)
                }
            } else {
                (vec![missed_all[0]], 0)
            }
        }
        MissedRunPolicy::RunOnceAfterRestart => {
            let last = *missed_all.last().unwrap_or(&now_utc);
            (vec![last], (total_due.saturating_sub(1)) as u32)
        }
        MissedRunPolicy::BoundedCatchUp { max_catchup } => {
            let cap = max_catchup.clamp(1, MAX_BOUNDED_CATCHUP) as usize;
            if total_due > cap {
                let start_idx = total_due - cap;
                (missed_all[start_idx..].to_vec(), start_idx as u32)
            } else {
                (missed_all, 0)
            }
        }
    };

    Ok(ReconcileOutcome {
        due_timestamps_utc: fire,
        skipped_missed_count: skipped,
        next_run_at_utc: future_next,
        dst_note: last_dst_note,
    })
}
