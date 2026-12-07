//! Event trigger normalization, symlink-safe filesystem containment, process probing, and internal-event matching.
//!
//! # Role in SON
//! Translates raw OS filesystem notifications (`FilesystemTriggerTracker`), OS process snapshots
//! (`ProcessTriggerMonitor`), and internal `EventBus` messages (`internal_event_matches_routine`)
//! into deduplicated, policy-checked trigger events for `AutomationEngine`.
//!
//! # Security & Concurrency Invariants
//! - `validate_monitored_file_path` rejects `..` parent traversal, symlink/Windows reparse-point
//!   roots, target symlinks, and intermediate symlink directories before canonicalization, and
//!   inspects ONLY file metadata (size/modified time)—never file contents.
//! - `FilesystemTriggerTracker` debounces bursty OS events, deduplicates identical `(kind, path,
//!   mtime, size)` tuples, and supports bounded directory rescans (`rescan_directory`) on watcher
//!   overflow (`Flag::Rescan`).
//! - `ProcessTriggerMonitor` forbids wildcard `*` process matching and emits rising/falling state
//!   edges rather than firing continuously every poll.
//! - `internal_event_matches_routine` enforces `allow_self_trigger` and `max_recursion_depth` to
//!   prevent infinite feedback loops between routines.

use crate::error::AutomationError;
use crate::model::{FsEventKind, InternalTriggerKind, ProcessEventKind, TriggerDefinition};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_runtime::{EventType, SonEvent};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use sysinfo::System;

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

// Check symlink or Windows NTFS reparse point (junction/mount point) without following it.
fn is_reparse_or_symlink(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Strictly validate that `candidate` resides inside canonicalized `root_dir`,
/// contains no traversal segments, and traverses zero symlinks or Windows reparse points.
/// Note: reads ONLY file metadata (`file_size`), NEVER reads file contents.
pub fn validate_monitored_file_path(
    root_dir: &Path,
    candidate: &Path,
    extension_filters: &[String],
    filename_contains: Option<&str>,
    max_file_size_bytes: u64,
    is_removed: bool,
) -> Result<PathBuf, AutomationError> {
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(AutomationError::PathBoundary(format!(
            "Rejected parent directory traversal in '{}'",
            candidate.display()
        )));
    }

    if is_reparse_or_symlink(root_dir) {
        return Err(AutomationError::PathBoundary(format!(
            "Monitored root '{}' cannot be a symbolic link or reparse point.",
            root_dir.display()
        )));
    }

    let canon_root = fs::canonicalize(root_dir).map_err(|e| {
        AutomationError::PathBoundary(format!(
            "Monitored root '{}' is unavailable: {e}",
            root_dir.display()
        ))
    })?;

    let resolved = if is_removed && !candidate.exists() {
        // For removed files, canonicalize parent directory safely and verify non-escape
        let parent = candidate.parent().ok_or_else(|| {
            AutomationError::PathBoundary("Removed path missing parent".to_string())
        })?;
        let fname = candidate.file_name().ok_or_else(|| {
            AutomationError::PathBoundary("Removed path missing file name".to_string())
        })?;
        let canon_parent = fs::canonicalize(parent).map_err(|e| {
            AutomationError::PathBoundary(format!("Removed parent unavailable: {e}"))
        })?;
        if !canon_parent.starts_with(&canon_root) {
            return Err(AutomationError::PathBoundary(format!(
                "Path '{}' escapes configured root '{}'.",
                candidate.display(),
                canon_root.display()
            )));
        }
        canon_parent.join(fname)
    } else {
        // Check symlink / reparse point before following canonicalize!
        if is_reparse_or_symlink(candidate) {
            return Err(AutomationError::PathBoundary(format!(
                "Rejected symbolic link or reparse point '{}'.",
                candidate.display()
            )));
        }
        // Also walk ancestor components between root and candidate for intermediate symlinks.
        if let Some(parent) = candidate.parent() {
            let mut cur = parent;
            while cur != root_dir && cur != canon_root && cur.starts_with(root_dir) {
                if is_reparse_or_symlink(cur) {
                    return Err(AutomationError::PathBoundary(format!(
                        "Rejected intermediate symlink/reparse directory '{}'.",
                        cur.display()
                    )));
                }
                let Some(up) = cur.parent() else { break };
                cur = up;
            }
        }
        let canon_file = fs::canonicalize(candidate).map_err(|e| {
            AutomationError::PathBoundary(format!(
                "Failed canonicalizing '{}': {e}",
                candidate.display()
            ))
        })?;
        if !canon_file.starts_with(&canon_root) {
            return Err(AutomationError::PathBoundary(format!(
                "Path '{}' escapes configured root '{}'.",
                canon_file.display(),
                canon_root.display()
            )));
        }
        let meta = fs::symlink_metadata(&canon_file)?;
        if meta.is_file() && meta.len() > max_file_size_bytes {
            return Err(AutomationError::QuotaExceeded(format!(
                "File '{}' size ({} bytes) exceeds configured limit ({max_file_size_bytes} bytes).",
                canon_file.display(),
                meta.len()
            )));
        }
        canon_file
    };

    if !extension_filters.is_empty() {
        let ext = resolved
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_default();
        let matched = extension_filters.iter().any(|f| {
            let norm = if f.starts_with('.') {
                f.to_ascii_lowercase()
            } else {
                format!(".{}", f.to_ascii_lowercase())
            };
            norm == ext
        });
        if !matched {
            return Err(AutomationError::Validation(format!(
                "File extension '{}' excluded by filter.",
                ext
            )));
        }
    }

    if let Some(substr) = filename_contains.map(str::trim).filter(|s| !s.is_empty()) {
        let fname = resolved
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !fname
            .to_ascii_lowercase()
            .contains(&substr.to_ascii_lowercase())
        {
            return Err(AutomationError::Validation(format!(
                "Filename '{fname}' excluded by substring filter '{substr}'."
            )));
        }
    }

    Ok(resolved)
}

/// Canonicalized, metadata-only filesystem event ready for routine deduplication and dispatch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizedFsEvent {
    pub kind: FsEventKind,
    pub canonical_path: PathBuf,
    pub file_size_bytes: u64,
    pub event_id: String,
    pub occurred_at: DateTime<Utc>,
}

type FsSnapshotMap = HashMap<String, HashMap<PathBuf, (u128, u64)>>;

/// Stateful per-routine filesystem event debouncer, deduplicator, and overflow rescan reconciler.
#[derive(Debug, Default)]
pub struct FilesystemTriggerTracker {
    pending: Mutex<HashMap<String, (DateTime<Utc>, NormalizedFsEvent)>>,
    seen_snapshots: Mutex<FsSnapshotMap>,
    recent_emitted: Mutex<HashMap<String, DateTime<Utc>>>,
}

impl FilesystemTriggerTracker {
    /// Submit an observed raw OS filesystem notification.
    /// Returns `Some(idempotency_key)` when immediate emission should occur (`debounce_ms == 0`),
    /// or buffers under debounce window until `drain_ready` fires.
    #[allow(clippy::too_many_arguments)]
    pub fn record_raw_event(
        &self,
        routine_id: &str,
        root_dir: &Path,
        kind: FsEventKind,
        candidate_path: &Path,
        allowed_kinds: &[FsEventKind],
        extension_filters: &[String],
        filename_contains: Option<&str>,
        max_file_size_bytes: u64,
        debounce_ms: u64,
        now_utc: DateTime<Utc>,
    ) -> Result<Option<NormalizedFsEvent>, AutomationError> {
        if !allowed_kinds.is_empty() && !allowed_kinds.contains(&kind) {
            return Ok(None);
        }

        let is_removed = matches!(kind, FsEventKind::Removed);
        let canon = validate_monitored_file_path(
            root_dir,
            candidate_path,
            extension_filters,
            filename_contains,
            max_file_size_bytes,
            is_removed,
        )?;

        let (file_size, mod_key) = if is_removed {
            (0u64, 0u128)
        } else {
            let meta = fs::symlink_metadata(&canon)?;
            if meta.is_dir() {
                return Ok(None);
            }
            let ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            (meta.len(), ns)
        };

        let dedup_sig = format!(
            "{routine_id}|{:?}|{}|{mod_key}|{file_size}",
            kind,
            canon.display()
        );
        {
            let mut recent = self.recent_emitted.lock();
            if let Some(prev_dt) = recent.get(&dedup_sig) {
                if (now_utc - *prev_dt).num_milliseconds() < (debounce_ms.max(250) as i64) {
                    return Ok(None);
                }
            }
            recent.retain(|_, ts| (now_utc - *ts).num_seconds() < 60);
        }

        let ev = NormalizedFsEvent {
            kind,
            canonical_path: canon.clone(),
            file_size_bytes: file_size,
            event_id: format!("fsev_{dedup_sig}"),
            occurred_at: now_utc,
        };

        if debounce_ms == 0 {
            self.recent_emitted.lock().insert(dedup_sig, now_utc);
            self.seen_snapshots
                .lock()
                .entry(routine_id.to_string())
                .or_default()
                .insert(canon, (mod_key, file_size));
            return Ok(Some(ev));
        }

        let key = format!("{routine_id}|{}", canon.display());
        self.pending.lock().insert(key, (now_utc, ev));
        Ok(None)
    }

    /// Flush buffered events whose `debounce_ms` quiet window has elapsed for `routine_id`.
    pub fn drain_debounced(
        &self,
        routine_id: &str,
        debounce_ms: u64,
        now_utc: DateTime<Utc>,
    ) -> Vec<NormalizedFsEvent> {
        let mut pending = self.pending.lock();
        let mut ready = Vec::new();
        let mut to_remove = Vec::new();
        for (k, (seen_at, ev)) in pending.iter() {
            if ev.canonical_path.to_string_lossy().is_empty()
                || !k.starts_with(&format!("{routine_id}|"))
            {
                continue;
            }
            if (now_utc - *seen_at).num_milliseconds() >= (debounce_ms as i64) {
                ready.push(ev.clone());
                to_remove.push(k.clone());
            }
        }
        for k in to_remove {
            pending.remove(&k);
        }
        if !ready.is_empty() {
            let mut recent = self.recent_emitted.lock();
            let mut snaps = self.seen_snapshots.lock();
            let rmap = snaps.entry(routine_id.to_string()).or_default();
            for ev in &ready {
                recent.insert(ev.event_id.trim_start_matches("fsev_").to_string(), now_utc);
                if let Ok(meta) = fs::symlink_metadata(&ev.canonical_path) {
                    let ns = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    rmap.insert(ev.canonical_path.clone(), (ns, meta.len()));
                }
            }
        }
        ready
    }

    /// Safe bounded directory rescan on watcher overflow (`notify::event::Flag::Rescan`) or startup.
    pub fn rescan_directory(
        &self,
        routine_id: &str,
        root_dir: &Path,
        extension_filters: &[String],
        filename_contains: Option<&str>,
        max_file_size_bytes: u64,
        now_utc: DateTime<Utc>,
    ) -> Result<Vec<NormalizedFsEvent>, AutomationError> {
        if is_reparse_or_symlink(root_dir) {
            return Err(AutomationError::PathBoundary(format!(
                "Root '{}' is a symlink/reparse point",
                root_dir.display()
            )));
        }
        let canon_root = fs::canonicalize(root_dir).map_err(|e| {
            AutomationError::PathBoundary(format!(
                "Monitored folder '{}' inaccessible during rescan: {e}",
                root_dir.display()
            ))
        })?;

        let mut discovered = Vec::new();
        let entries = fs::read_dir(&canon_root)?;
        let mut snaps = self.seen_snapshots.lock();
        let known = snaps.entry(routine_id.to_string()).or_default();

        for entry in entries.flatten().take(500) {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                continue;
            }
            let Ok(valid) = validate_monitored_file_path(
                &canon_root,
                &path,
                extension_filters,
                filename_contains,
                max_file_size_bytes,
                false,
            ) else {
                continue;
            };
            let ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let tuple = (ns, meta.len());
            let prev = known.insert(valid.clone(), tuple);
            let kind = match prev {
                None => FsEventKind::Created,
                Some(old) if old != tuple => FsEventKind::Modified,
                Some(_) => continue,
            };
            discovered.push(NormalizedFsEvent {
                kind,
                canonical_path: valid.clone(),
                file_size_bytes: meta.len(),
                event_id: format!(
                    "rescan_{routine_id}_{}_{ns}_{}",
                    valid.display(),
                    meta.len()
                ),
                occurred_at: now_utc,
            });
        }
        Ok(discovered)
    }

    /// Seed the initial directory snapshot when a filesystem routine is created so pre-existing files do not fire as Created.
    pub fn seed_existing_snapshot(
        &self,
        routine_id: &str,
        root_dir: &Path,
        extension_filters: &[String],
        filename_contains: Option<&str>,
        max_file_size_bytes: u64,
    ) -> Result<(), AutomationError> {
        let _ = self.rescan_directory(
            routine_id,
            root_dir,
            extension_filters,
            filename_contains,
            max_file_size_bytes,
            Utc::now(),
        )?;
        Ok(())
    }
}

/// Abstraction over OS process enumeration (returning lowercase name + PID pairs).
pub trait ProcessProbe: Send + Sync + std::fmt::Debug {
    fn running_processes(&self) -> Result<Vec<(String, u32)>, AutomationError>;
}

// Reused sysinfo::System instance to avoid reallocating process tables on every poll tick.
static SHARED_AUTOMATION_PROC_SYS: LazyLock<Mutex<Option<System>>> =
    LazyLock::new(|| Mutex::new(None));

/// Production `ProcessProbe` backed by a shared `sysinfo::System`.
#[derive(Debug, Default)]
pub struct SysinfoProcessProbe;

impl ProcessProbe for SysinfoProcessProbe {
    fn running_processes(&self) -> Result<Vec<(String, u32)>, AutomationError> {
        let mut guard = SHARED_AUTOMATION_PROC_SYS.lock();
        if guard.is_none() {
            let created = System::new().map_err(|e| {
                AutomationError::Validation(format!("Process probe unavailable: {e}"))
            })?;
            *guard = Some(created);
        }
        let Some(sys) = guard.as_mut() else {
            return Ok(Vec::new());
        };
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::All,
            true,
            sysinfo::ProcessRefreshKind::nothing(),
        );
        let list = sys
            .processes()
            .iter()
            .map(|(pid, proc_info)| {
                (
                    proc_info.name().to_string_lossy().to_ascii_lowercase(),
                    pid.as_u32(),
                )
            })
            .collect();
        Ok(list)
    }
}

/// In-memory `ProcessProbe` double for deterministic process-trigger and condition tests.
#[derive(Debug, Default)]
pub struct MockProcessProbe {
    pub processes: Mutex<Vec<(String, u32)>>,
}

impl MockProcessProbe {
    pub fn set(&self, list: Vec<(String, u32)>) {
        *self.processes.lock() = list;
    }
}

impl ProcessProbe for MockProcessProbe {
    fn running_processes(&self) -> Result<Vec<(String, u32)>, AutomationError> {
        Ok(self.processes.lock().clone())
    }
}

/// State-edge event produced when a monitored process starts, stops, crashes, or is unavailable.
#[derive(Debug, Clone)]
pub struct ProcessTriggerEvent {
    pub process_name: String,
    pub kind: ProcessEventKind,
    pub pid: Option<u32>,
    pub event_id: String,
}

/// Tracks previous PIDs per `(routine_id, process_name)` to emit edge-triggered process events.
#[derive(Debug, Default)]
pub struct ProcessTriggerMonitor {
    /// `(routine_id, lower_process_name)` -> active PIDs seen last poll
    previous_pids: Mutex<HashMap<(String, String), HashSet<u32>>>,
    edge_counter: Mutex<u64>,
}

impl ProcessTriggerMonitor {
    /// Poll ONLY explicitly configured process names for one routine and return state-edge events.
    pub fn evaluate_routine(
        &self,
        routine_id: &str,
        trigger: &TriggerDefinition,
        probe: &dyn ProcessProbe,
    ) -> Result<Vec<ProcessTriggerEvent>, AutomationError> {
        let TriggerDefinition::Process {
            process_names,
            events,
        } = trigger
        else {
            return Ok(vec![]);
        };
        if process_names.is_empty() {
            return Ok(vec![]);
        }

        let live = probe.running_processes()?;
        let mut out = Vec::new();
        let mut prev_map = self.previous_pids.lock();

        for raw_target in process_names {
            let target = raw_target.trim().to_ascii_lowercase();
            if target.is_empty() || target == "*" {
                continue;
            }
            let current_pids: HashSet<u32> = live
                .iter()
                .filter(|(name, _)| {
                    *name == target || name.strip_suffix(".exe") == Some(target.as_str())
                })
                .map(|(_, pid)| *pid)
                .collect();

            let key = (routine_id.to_string(), target.clone());
            let prev = prev_map.insert(key, current_pids.clone());

            match prev {
                None => {
                    if current_pids.is_empty() && events.contains(&ProcessEventKind::Unavailable) {
                        let mut c = self.edge_counter.lock();
                        *c += 1;
                        out.push(ProcessTriggerEvent {
                            process_name: raw_target.clone(),
                            kind: ProcessEventKind::Unavailable,
                            pid: None,
                            event_id: format!("proc_{routine_id}_{target}_unavail_{}", *c),
                        });
                    }
                }
                Some(old_pids) => {
                    if old_pids.is_empty() && !current_pids.is_empty() {
                        if events.contains(&ProcessEventKind::Started) {
                            let mut c = self.edge_counter.lock();
                            *c += 1;
                            out.push(ProcessTriggerEvent {
                                process_name: raw_target.clone(),
                                kind: ProcessEventKind::Started,
                                pid: current_pids.iter().next().copied(),
                                event_id: format!("proc_{routine_id}_{target}_started_{}", *c),
                            });
                        }
                    } else if !old_pids.is_empty() && current_pids.is_empty() {
                        for k in [
                            ProcessEventKind::Stopped,
                            ProcessEventKind::Crashed,
                            ProcessEventKind::Unavailable,
                        ] {
                            if events.contains(&k) {
                                let mut c = self.edge_counter.lock();
                                *c += 1;
                                out.push(ProcessTriggerEvent {
                                    process_name: raw_target.clone(),
                                    kind: k,
                                    pid: old_pids.iter().next().copied(),
                                    event_id: format!("proc_{routine_id}_{target}_{k:?}_{}", *c),
                                });
                                break;
                            }
                        }
                    }
                }
            }
        }

        Ok(out)
    }
}

pub fn map_son_event_to_internal_kind(ev: &SonEvent) -> Option<InternalTriggerKind> {
    match ev.event_type {
        EventType::WorkflowCompleted => Some(InternalTriggerKind::WorkflowCompleted),
        EventType::WorkflowFailed => Some(InternalTriggerKind::WorkflowFailed),
        EventType::BrowserSessionCrashed => Some(InternalTriggerKind::BrowserSessionCrashed),
        EventType::ComputerUseFailed => Some(InternalTriggerKind::ComputerUseFailed),
        EventType::ApprovalResolved => Some(InternalTriggerKind::ApprovalReceived),
        EventType::ApprovalExpired => Some(InternalTriggerKind::ApprovalExpired),
        EventType::BackendRecovered => Some(InternalTriggerKind::BackendRecovered),
        _ => None,
    }
}

/// Filter an internal `SonEvent` against a routine's `InternalEvent` trigger and recursion guard.
pub fn internal_event_matches_routine(
    routine_id: &str,
    trigger: &TriggerDefinition,
    ev: &SonEvent,
) -> Option<(InternalTriggerKind, u32, Value)> {
    let TriggerDefinition::InternalEvent {
        event_types,
        allow_self_trigger,
        max_recursion_depth,
    } = trigger
    else {
        return None;
    };
    let kind = map_son_event_to_internal_kind(ev)?;
    if !event_types.contains(&kind) {
        return None;
    }

    let source_routine = ev.payload.get("routine_id").and_then(|v| v.as_str());
    let depth = ev
        .payload
        .get("recursion_depth")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;

    if source_routine == Some(routine_id) && (!allow_self_trigger || depth >= *max_recursion_depth)
    {
        return None;
    }

    Some((
        kind,
        depth.saturating_add(1),
        json!({
            "event_type": ev.event_type,
            "source": ev.source,
            "session_id": ev.session_id,
            "request_id": ev.request_id,
        }),
    ))
}
