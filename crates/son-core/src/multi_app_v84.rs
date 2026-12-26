//! SON V8.4 — Project Skydive: Unified Multi-Application Computer-Use Runtime,
//! Unexpected-Dialog Guard, App-Closure Recovery, Cross-App Context Handoff,
//! and Durable SQLite Checkpoint Store (reusing `live_sessions.db`).
//!
//! Supported scope (explicitly bounded — zero claim of universal Windows app support):
//! 1. Chromium-based browsers (`chrome.exe`, `msedge.exe`, `brave.exe`, `opera.exe`)
//! 2. Windows File Explorer (`explorer.exe`)
//! 3. Windows Notepad (`notepad.exe`)
//! 4. SON itself (`son.desktop.exe`, internal approved commands only)

use chrono::Utc;
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use son_windows::{UIElement, WindowInfo};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// Current UNIX timestamp in milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Explicitly supported V8.4 target applications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportedApp {
    ChromiumBrowser,
    FileExplorer,
    Notepad,
    SonDesktop,
    Unsupported,
}

impl SupportedApp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ChromiumBrowser => "chromium_browser",
            Self::FileExplorer => "file_explorer",
            Self::Notepad => "notepad",
            Self::SonDesktop => "son_desktop",
            Self::Unsupported => "unsupported",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ChromiumBrowser => "Chromium Browser",
            Self::FileExplorer => "Windows File Explorer",
            Self::Notepad => "Windows Notepad",
            Self::SonDesktop => "SON Desktop",
            Self::Unsupported => "Unsupported Application",
        }
    }

    pub fn primary_adapter(self) -> &'static str {
        match self {
            Self::ChromiumBrowser => "chromium_cdp_then_uia",
            Self::FileExplorer => "windows_uia_win32",
            Self::Notepad => "windows_uia_readback",
            Self::SonDesktop => "internal_ipc_commands",
            Self::Unsupported => "read_only_observe",
        }
    }
}

/// Classify a running Windows process/title into the supported V8.4 app matrix.
pub fn detect_supported_app(process_name: &str, title: &str) -> SupportedApp {
    let p = process_name.trim().to_ascii_lowercase();
    let t = title.trim().to_ascii_lowercase();
    if matches!(p.as_str(), "chrome.exe" | "msedge.exe" | "brave.exe" | "opera.exe")
        || p.contains("chrome")
        || p.contains("msedge")
        || p.contains("opera")
    {
        SupportedApp::ChromiumBrowser
    } else if p == "explorer.exe" || t == "file explorer" {
        SupportedApp::FileExplorer
    } else if p == "notepad.exe" || t.ends_with(" - notepad") || t == "notepad" {
        SupportedApp::Notepad
    } else if p.contains("son.desktop") {
        SupportedApp::SonDesktop
    } else {
        SupportedApp::Unsupported
    }
}

/// Authoritative perception channel used for an observation (facts vs. model interpretations).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerceptionSource {
    BrowserDom,
    WindowsUia,
    AccessibilityTree,
    Win32Metadata,
    ScreenCaptureOcr,
    VisionModel,
    InternalCommand,
    FilesystemRead,
}

impl PerceptionSource {
    pub fn is_direct_observation(self) -> bool {
        !matches!(self, Self::VisionModel)
    }
}

/// Unified computer-use capability verbs routed through the existing execution stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseCapability {
    EnumerateWindows,
    IdentifyForeground,
    ActivateWindow,
    InspectUiaTree,
    ReadControlText,
    ClickControl,
    EnterText,
    Scroll,
    MouseClickCoordinate,
    KeyboardInput,
    ScreenshotCapture,
    BrowserDomInspect,
    FileOperation,
    VerifyState,
}

impl ComputerUseCapability {
    pub fn is_consequential(self) -> bool {
        matches!(
            self,
            Self::ClickControl
                | Self::EnterText
                | Self::MouseClickCoordinate
                | Self::KeyboardInput
                | Self::FileOperation
        )
    }

    pub fn is_read_only(self) -> bool {
        matches!(
            self,
            Self::EnumerateWindows
                | Self::IdentifyForeground
                | Self::InspectUiaTree
                | Self::ReadControlText
                | Self::ScreenshotCapture
                | Self::BrowserDomInspect
                | Self::VerifyState
        )
    }
}

/// Explicit per-step state distinguishing completed, pending, approval-gated, failed, and unverified work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MultiAppStepStatus {
    Pending,
    WaitingForApproval,
    Running,
    Completed,
    Failed,
    Unverified,
    NeedsUserIntervention,
    Cancelled,
}

impl MultiAppStepStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::WaitingForApproval => "waiting_for_approval",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Unverified => "unverified",
            Self::NeedsUserIntervention => "needs_user_intervention",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

/// Unexpected modal/confirmation/error dialog alert halting unsafe automation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DialogAlert {
    pub hwnd: isize,
    pub title: String,
    pub class_name: String,
    pub reason: String,
    pub detected_buttons: Vec<String>,
    pub requires_user_decision: bool,
}

/// Detect unexpected modal, save-changes, error, credential, or confirmation dialogs.
/// Never auto-clicks dialog buttons; halts execution and asks the user how to proceed.
pub fn detect_unexpected_dialog(win: &WindowInfo, ui_elements: &[UIElement]) -> Option<DialogAlert> {
    let title_l = win.title.trim().to_ascii_lowercase();
    let cls_l = win.class_name.trim().to_ascii_lowercase();

    let is_win32_dialog_class = cls_l == "#32770" || cls_l.contains("contentdialog");
    let dialog_keywords = [
        "do you want to save",
        "save changes",
        "unsaved changes",
        "access denied",
        "confirm",
        "replace file",
        "error",
        "warning",
        "cannot find",
        "not responding",
        "sign in",
        "permission",
    ];
    let title_hit = dialog_keywords.iter().any(|k| title_l.contains(k));

    let mut action_buttons = Vec::new();
    let mut element_text_hit = false;
    for el in ui_elements {
        let name_l = el.name.trim().to_ascii_lowercase();
        let cls_l = el.class_name.trim().to_ascii_lowercase();
        let is_button = el.control_type_id == 50_000 || cls_l.contains("button");
        let is_text_or_container =
            matches!(el.control_type_id, 50_020 | 50_032 | 50_033)
                || cls_l.contains("static")
                || cls_l.contains("textblock");
        if is_button
            && matches!(
                name_l.as_str(),
                "save"
                    | "don't save"
                    | "dont save"
                    | "cancel"
                    | "ok"
                    | "yes"
                    | "no"
                    | "replace"
                    | "retry"
                    | "close"
                    | "allow"
                    | "deny"
            )
        {
            action_buttons.push(el.name.trim().to_string());
        }
        if dialog_keywords.iter().any(|k| name_l.contains(k)) && is_text_or_container {
            element_text_hit = true;
        }
    }

    let modal_button_combo = action_buttons.len() >= 2
        && (action_buttons.iter().any(|b| b.eq_ignore_ascii_case("cancel"))
            || action_buttons.iter().any(|b| b.eq_ignore_ascii_case("don't save")));

    if is_win32_dialog_class || title_hit || (element_text_hit && !action_buttons.is_empty()) || modal_button_combo {
        let reason = if is_win32_dialog_class {
            format!("Modal dialog class '{}' detected.", win.class_name)
        } else if title_hit {
            format!("Dialog indicator detected in window title '{}'.", win.title)
        } else if element_text_hit {
            "Warning/confirmation/error message detected inside UI Automation tree.".to_string()
        } else {
            format!("Modal confirmation buttons detected: {}", action_buttons.join(", "))
        };
        return Some(DialogAlert {
            hwnd: win.hwnd,
            title: win.title.clone(),
            class_name: win.class_name.clone(),
            reason,
            detected_buttons: action_buttons,
            requires_user_decision: true,
        });
    }
    None
}

/// Check whether a target window/application is still open during a multi-step task.
/// Security invariant: when `expected_hwnd` is provided, NEVER fall back to an unrelated
/// window of the same application (prevents leaking input into another open user document).
pub fn check_target_app_alive(
    expected_hwnd: Option<isize>,
    expected_app: SupportedApp,
    current_windows: &[WindowInfo],
) -> Result<WindowInfo, String> {
    if let Some(hwnd) = expected_hwnd {
        if let Some(exact) = current_windows.iter().find(|w| w.hwnd == hwnd) {
            return Ok(exact.clone());
        }
        return Err(format!(
            "Target window (HWND {hwnd}) for '{}' closed or disappeared during execution. No consequential input was re-sent.",
            expected_app.display_name()
        ));
    }
    if let Some(matching) = current_windows
        .iter()
        .find(|w| detect_supported_app(&w.process_name, &w.title) == expected_app)
    {
        return Ok(matching.clone());
    }
    Err(format!(
        "Target application '{}' closed or disappeared during execution. No consequential input was re-sent.",
        expected_app.display_name()
    ))
}

/// Conservative retry policy: ONLY transient read-only observation steps may auto-retry once.
/// Consequential actions (clicks, text entry, file writes) NEVER blindly retry.
pub fn should_retry_step(capability: ComputerUseCapability, retry_count: u32, max_retries: u32) -> bool {
    capability.is_read_only() && retry_count < max_retries.min(1)
}

/// Bounded context carried safely across application transitions (e.g. Browser -> Explorer -> Notepad).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppTransitionContext {
    pub source_app: SupportedApp,
    pub source_label: String,
    pub perception_source: PerceptionSource,
    pub artifact_path: Option<String>,
    pub summary_fenced: String,
    pub captured_at_ms: u64,
}

/// Single durable checkpointed step inside a multi-application task.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiAppStepRecord {
    pub index: usize,
    pub app_kind: SupportedApp,
    pub capability: ComputerUseCapability,
    pub tool_name: String,
    pub description: String,
    pub perception_source: PerceptionSource,
    pub requires_approval: bool,
    pub status: MultiAppStepStatus,
    pub retry_count: u32,
    pub max_retries: u32,
    pub verified: bool,
    pub evidence: Option<String>,
    pub error_reason: Option<String>,
    pub updated_at_ms: u64,
}

/// Durable checkpointed multi-application task snapshot served to WPF `Live Session`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiAppTaskRecord {
    pub task_id: String,
    pub workflow_id: String,
    pub workflow_kind: String,
    pub goal: String,
    pub status: String,
    pub approval_id: Option<String>,
    pub current_step_index: usize,
    pub active_app: SupportedApp,
    pub foreground_window: String,
    pub perception_source: PerceptionSource,
    pub target_path: Option<String>,
    pub target_hwnd: Option<isize>,
    pub content_sha256: Option<String>,
    #[serde(default, skip_serializing)]
    pub payload_text: String,
    #[serde(default)]
    pub approval_preview: Option<String>,
    #[serde(default)]
    pub target_binding: Option<ComputerActionTarget>,
    pub transition_context: Option<AppTransitionContext>,
    pub dialog_alert: Option<DialogAlert>,
    pub recovery_note: Option<String>,
    pub steps: Vec<MultiAppStepRecord>,
    pub updated_at_utc: String,
}

/// Durable SQLite persistence for multi-app checkpoints inside existing `live_sessions.db`.
pub struct MultiAppCheckpointStore {
    conn: Mutex<Connection>,
    /// In-memory pending payload & redacted preview keyed by `task_id` so raw
    /// untrusted/sensitive text is never persisted to SQLite and can never auto-replay.
    pending_payload: Mutex<Option<(String, String, Option<String>)>>,
    /// In-memory pending raw computer-action approval ticket IDs for Kill Switch revocation.
    pending_action_tickets: Mutex<Vec<String>>,
}

impl std::fmt::Debug for MultiAppCheckpointStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MultiAppCheckpointStore").finish()
    }
}

impl MultiAppCheckpointStore {
    /// Initialize tables inside existing `memory_dir/live_sessions.db` (zero duplicate DB).
    pub fn open_in_live_db(memory_dir: &Path) -> Result<Self, String> {
        if let Some(parent) = memory_dir.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::create_dir_all(memory_dir);
        let db_path = memory_dir.join("live_sessions.db");
        let conn = Connection::open(db_path)
            .map_err(|e| format!("Failed opening live_sessions.db for V8.4 checkpoints: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS multi_app_tasks (
                 task_id TEXT PRIMARY KEY,
                 workflow_id TEXT NOT NULL,
                 workflow_kind TEXT NOT NULL,
                 goal TEXT NOT NULL,
                 status TEXT NOT NULL,
                 approval_id TEXT,
                 current_step_index INTEGER NOT NULL DEFAULT 0,
                 record_json TEXT NOT NULL,
                 updated_at_utc TEXT NOT NULL
             );",
        )
        .map_err(|e| format!("Failed creating multi_app_tasks schema: {e}"))?;

        // Safety invariant: never auto-replay incomplete multi-app tasks after restart.
        let now_str = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE multi_app_tasks
             SET status = 'recovery_required',
                 updated_at_utc = ?1
             WHERE status IN ('pending', 'running', 'waiting_for_approval', 'needs_user_intervention')",
            params![now_str],
        )
        .map_err(|e| format!("Failed reconciling stale multi_app_tasks: {e}"))?;
        Ok(Self {
            conn: Mutex::new(conn),
            pending_payload: Mutex::new(None),
            pending_action_tickets: Mutex::new(Vec::new()),
        })
    }

    pub fn save(&self, rec: &MultiAppTaskRecord) -> Result<(), String> {
        if matches!(
            rec.status.as_str(),
            "completed" | "failed" | "cancelled" | "recovery_required"
        ) {
            let mut pp = self.pending_payload.lock();
            if pp.as_ref().map(|(id, _, _)| id.as_str()) == Some(rec.task_id.as_str()) {
                *pp = None;
            }
        } else if !rec.payload_text.is_empty() {
            *self.pending_payload.lock() = Some((
                rec.task_id.clone(),
                rec.payload_text.clone(),
                rec.approval_preview.clone(),
            ));
        }
        // Never write approval preview text to SQLite on disk either.
        let mut disk_rec = rec.clone();
        disk_rec.approval_preview = None;
        let json_str = serde_json::to_string(&disk_rec)
            .map_err(|e| format!("Serialize checkpoint failed: {e}"))?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO multi_app_tasks (task_id, workflow_id, workflow_kind, goal, status, approval_id, current_step_index, record_json, updated_at_utc)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(task_id) DO UPDATE SET
               status = excluded.status,
               approval_id = excluded.approval_id,
               current_step_index = excluded.current_step_index,
               record_json = excluded.record_json,
               updated_at_utc = excluded.updated_at_utc",
            params![
                rec.task_id,
                rec.workflow_id,
                rec.workflow_kind,
                rec.goal,
                rec.status,
                rec.approval_id,
                rec.current_step_index as i64,
                json_str,
                rec.updated_at_utc,
            ],
        )
        .map_err(|e| format!("Save multi_app checkpoint failed: {e}"))?;
        Ok(())
    }

    pub fn latest(&self) -> Option<MultiAppTaskRecord> {
        let conn = self.conn.lock();
        let row: Result<(String, String), _> = conn.query_row(
            "SELECT status, record_json FROM multi_app_tasks ORDER BY updated_at_utc DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        );
        let (db_status, raw) = row.ok()?;
        let mut rec: MultiAppTaskRecord = serde_json::from_str(&raw).ok()?;
        if db_status == "recovery_required" && rec.status != "recovery_required" {
            rec.status = "recovery_required".to_string();
            rec.recovery_note = Some(
                "Backend restarted before this multi-app task finished; inspect prior state before re-authorizing any consequential step."
                    .to_string(),
            );
            for s in &mut rec.steps {
                if matches!(
                    s.status,
                    MultiAppStepStatus::Running | MultiAppStepStatus::WaitingForApproval
                ) {
                    s.status = MultiAppStepStatus::NeedsUserIntervention;
                }
            }
        } else if let Some((id, txt, prev)) = self.pending_payload.lock().as_ref() {
            if id == &rec.task_id {
                rec.payload_text = txt.clone();
                rec.approval_preview = prev.clone();
            }
        }
        Some(rec)
    }

    pub fn count_recovery_required(&self) -> usize {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT COUNT(*) FROM multi_app_tasks WHERE status = 'recovery_required'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n.max(0) as usize)
        .unwrap_or(0)
    }

    pub fn acknowledge_recovery(&self) -> Result<usize, String> {
        *self.pending_payload.lock() = None;
        self.pending_action_tickets.lock().clear();
        let now_str = Utc::now().to_rfc3339();
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE multi_app_tasks SET status = 'cancelled', updated_at_utc = ?1 WHERE status = 'recovery_required'",
            params![now_str],
        )
        .map_err(|e| format!("Failed acknowledging multi_app recovery: {e}"))
    }
    /// Track an issued raw computer-action approval ticket in memory for Kill Switch revocation.
    pub fn track_action_ticket(&self, approval_id: String) {
        let mut list = self.pending_action_tickets.lock();
        if !list.iter().any(|x| x == &approval_id) {
            list.push(approval_id);
        }
    }

    /// Drain all tracked raw computer-action approval ticket IDs (used on Kill Switch).
    pub fn drain_action_tickets(&self) -> Vec<String> {
        std::mem::take(&mut *self.pending_action_tickets.lock())
    }
}

/// Helper building structured step blueprints for the three core V8.4 multi-app workflows.
pub fn build_multi_app_plan_steps(
    workflow_kind: &str,
    target_filename: Option<&str>,
) -> Vec<MultiAppStepRecord> {
    let ts = now_ms();
    let mk = |idx, app, cap, tool: &str, desc: String, perc, appr, max_r| MultiAppStepRecord {
        index: idx,
        app_kind: app,
        capability: cap,
        tool_name: tool.to_string(),
        description: desc,
        perception_source: perc,
        requires_approval: appr,
        status: if appr {
            MultiAppStepStatus::WaitingForApproval
        } else {
            MultiAppStepStatus::Pending
        },
        retry_count: 0,
        max_retries: max_r,
        verified: false,
        evidence: None,
        error_reason: None,
        updated_at_ms: ts,
    };

    match workflow_kind {
        "browser_explorer_notepad" => {
            let fname = target_filename.unwrap_or("summary.md");
            vec![
                mk(
                    1,
                    SupportedApp::ChromiumBrowser,
                    ComputerUseCapability::BrowserDomInspect,
                    "browser.inspect_tab",
                    "Extract & fence content from active browser tab (CDP)".to_string(),
                    PerceptionSource::BrowserDom,
                    false,
                    1,
                ),
                mk(
                    2,
                    SupportedApp::FileExplorer,
                    ComputerUseCapability::FileOperation,
                    "create_file",
                    format!("Create '{fname}' inside user-selected folder"),
                    PerceptionSource::FilesystemRead,
                    true,
                    0,
                ),
                mk(
                    3,
                    SupportedApp::Notepad,
                    ComputerUseCapability::EnterText,
                    "computer.verify_notepad",
                    format!("Open '{fname}' in Notepad & verify content via UIA readback"),
                    PerceptionSource::WindowsUia,
                    true,
                    0,
                ),
                mk(
                    4,
                    SupportedApp::SonDesktop,
                    ComputerUseCapability::VerifyState,
                    "read_file",
                    "Independent SHA-256 read-back verification of saved file".to_string(),
                    PerceptionSource::FilesystemRead,
                    false,
                    1,
                ),
            ]
        }
        "explorer_document_summary" => {
            let fname = target_filename.unwrap_or("project_summary.md");
            vec![
                mk(
                    1,
                    SupportedApp::FileExplorer,
                    ComputerUseCapability::InspectUiaTree,
                    "computer.inspect_window",
                    "Inspect selected folder & locate target document".to_string(),
                    PerceptionSource::WindowsUia,
                    false,
                    1,
                ),
                mk(
                    2,
                    SupportedApp::FileExplorer,
                    ComputerUseCapability::FileOperation,
                    "read_file",
                    "Read & fence source document contents".to_string(),
                    PerceptionSource::FilesystemRead,
                    false,
                    1,
                ),
                mk(
                    3,
                    SupportedApp::FileExplorer,
                    ComputerUseCapability::FileOperation,
                    "create_file",
                    format!("Write summary document '{fname}'"),
                    PerceptionSource::FilesystemRead,
                    true,
                    0,
                ),
                mk(
                    4,
                    SupportedApp::SonDesktop,
                    ComputerUseCapability::VerifyState,
                    "read_file",
                    "Verify saved summary exists, non-empty, SHA-256 matches".to_string(),
                    PerceptionSource::FilesystemRead,
                    false,
                    1,
                ),
            ]
        }
        _ => vec![
            mk(
                1,
                SupportedApp::ChromiumBrowser,
                ComputerUseCapability::ReadControlText,
                "computer.read_text",
                "Read & fence information from source application".to_string(),
                PerceptionSource::WindowsUia,
                false,
                1,
            ),
            mk(
                2,
                SupportedApp::Notepad,
                ComputerUseCapability::EnterText,
                "computer.enter_text",
                "Transfer approved content into destination application".to_string(),
                PerceptionSource::WindowsUia,
                true,
                0,
            ),
            mk(
                3,
                SupportedApp::Notepad,
                ComputerUseCapability::VerifyState,
                "computer.read_text",
                "Verify transferred content in destination app via UIA readback".to_string(),
                PerceptionSource::WindowsUia,
                false,
                1,
            ),
        ],
    }
}

/// Mint a fresh task ID (`mapptask_<hex>`).
pub fn new_multi_app_task_id() -> String {
    format!("mapptask_{}", Uuid::new_v4().simple())
}

/// Lowercase hex SHA-256 digest of arbitrary bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Lowercase hex SHA-256 digest used to bind raw text payloads and parameter sets
/// inside `ApprovalManager` without storing sensitive plaintext.
pub fn sha256_hex_str(input: &str) -> String {
    sha256_hex(input.as_bytes())
}

/// Immutable target-identity & payload binding for consequential raw computer actions
/// (`computer.click_element`, `computer.enter_text`). Serialized into `ApprovalManager`'s
/// canonical argument digest so an approval for one window/process/control/text cannot
/// authorize any other action.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComputerActionTarget {
    pub operation: String,
    pub task_id: String,
    pub workflow_id: String,
    pub app_kind: SupportedApp,
    pub process_name: String,
    pub resolved_pid: u32,
    pub hwnd: isize,
    pub automation_id: String,
    pub element_name: String,
    pub control_type_id: i32,
    pub element_class_name: String,
    pub selector_automation_id: Option<String>,
    pub selector_name: Option<String>,
    pub text_sha256: Option<String>,
    pub text_len: Option<usize>,
    pub params_sha256: String,
}

impl ComputerActionTarget {
    /// Deterministic JSON representation hashed by `ApprovalManager::canonical_args_hash`.
    /// Never includes raw plaintext sensitive input — only `text_sha256` and `text_len`.
    pub fn to_canonical_approval_args(&self) -> serde_json::Value {
        serde_json::json!({
            "operation": self.operation,
            "task_id": self.task_id,
            "workflow_id": self.workflow_id,
            "app_kind": self.app_kind.as_str(),
            "process_name": self.process_name.to_ascii_lowercase(),
            "resolved_pid": self.resolved_pid,
            "hwnd": self.hwnd,
            "automation_id": self.automation_id,
            "element_name": self.element_name,
            "control_type_id": self.control_type_id,
            "element_class_name": self.element_class_name,
            "selector_automation_id": self.selector_automation_id,
            "selector_name": self.selector_name,
            "text_sha256": self.text_sha256,
            "text_len": self.text_len,
            "params_sha256": self.params_sha256,
        })
    }

    /// Re-validate live window + process + optional UIA control identity before consuming an approval.
    pub fn validate_live_target(
        &self,
        live_win: &WindowInfo,
        live_elem: Option<&UIElement>,
    ) -> Result<(), String> {
        if live_win.hwnd != self.hwnd {
            return Err(format!(
                "Target HWND mismatch (approved {}, live {}). Failing closed.",
                self.hwnd, live_win.hwnd
            ));
        }
        if live_win.resolved_pid != self.resolved_pid {
            return Err(format!(
                "Target process PID mismatch (approved {}, live {}). Failing closed.",
                self.resolved_pid, live_win.resolved_pid
            ));
        }
        if !live_win.process_name.eq_ignore_ascii_case(&self.process_name) {
            return Err(format!(
                "Target process mismatch (approved '{}', live '{}'). Failing closed.",
                self.process_name, live_win.process_name
            ));
        }
        let live_app = detect_supported_app(&live_win.process_name, &live_win.title);
        if live_app != self.app_kind {
            return Err(format!(
                "Target application class mismatch (approved '{}', live '{}'). Failing closed.",
                self.app_kind.as_str(),
                live_app.as_str()
            ));
        }
        if let Some(el) = live_elem {
            if !el.is_enabled {
                return Err("Target UIA element is disabled. Failing closed.".to_string());
            }
            if !el.automation_id.eq_ignore_ascii_case(&self.automation_id)
                || !el.name.eq_ignore_ascii_case(&self.element_name)
                || el.control_type_id != self.control_type_id
                || !el.class_name.eq_ignore_ascii_case(&self.element_class_name)
            {
                return Err(format!(
                    "Target UIA element identity drifted (approved aid='{}', name='{}', type={}, class='{}'; live aid='{}', name='{}', type={}, class='{}'). Failing closed.",
                    self.automation_id,
                    self.element_name,
                    self.control_type_id,
                    self.element_class_name,
                    el.automation_id,
                    el.name,
                    el.control_type_id,
                    el.class_name
                ));
            }
        }
        Ok(())
    }
}

/// Strictly resolve a single UI Automation control from an inspected window snapshot.
/// Never falls back to substring matching or similarly named controls; fails closed if
/// zero or multiple enabled controls match.
pub fn resolve_exact_uia_element(
    elements: &[UIElement],
    automation_id: Option<&str>,
    name: Option<&str>,
) -> Result<UIElement, String> {
    let aid_f = automation_id.map(str::trim).filter(|s| !s.is_empty());
    let name_f = name.map(str::trim).filter(|s| !s.is_empty());
    if aid_f.is_none() && name_f.is_none() {
        return Err(
            "Explicit automation_id or exact element name is required to resolve a UIA control."
                .to_string(),
        );
    }

    let matches: Vec<&UIElement> = elements
        .iter()
        .filter(|el| {
            let aid_ok = aid_f.is_none_or(|a| el.automation_id.eq_ignore_ascii_case(a));
            let name_ok = name_f.is_none_or(|n| el.name.eq_ignore_ascii_case(n));
            aid_ok && name_ok
        })
        .collect();

    if matches.is_empty() {
        return Err(format!(
            "Exact UIA control not found (automation_id={aid_f:?}, name={name_f:?}); zero fallback performed."
        ));
    }
    if matches.len() > 1 {
        return Err(format!(
            "Ambiguous UIA selector (matched {} controls for automation_id={aid_f:?}, name={name_f:?}). Failing closed.",
            matches.len()
        ));
    }
    let el = matches[0];
    if !el.is_enabled {
        return Err(format!(
            "Matched UIA control '{}' is disabled. Failing closed.",
            el.name
        ));
    }
    Ok(el.clone())
}
