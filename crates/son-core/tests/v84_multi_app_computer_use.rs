#![allow(clippy::expect_used, clippy::unwrap_used)]

//! SON V8.4 integration & unit test suite (Level 1 fixture-based):
//! - Supported application classification (Browser, Explorer, Notepad, SON, Unsupported)
//! - Unexpected modal/save-changes/error dialog detection (stops unsafe automation)
//! - Target application closure detection & safe non-replay error
//! - Conservative retry policy (read-only max 1 retry, consequential NEVER auto-retries)
//! - Durable SQLite checkpoint store inside `live_sessions.db` & crash-restart `recovery_required`
//! - Multi-step blueprint generation for Workflows A, B, and C

use chrono::Utc;
use son_core::{
    build_multi_app_plan_steps, check_target_app_alive, detect_supported_app,
    detect_unexpected_dialog, new_multi_app_task_id, should_retry_step, ComputerUseCapability,
    MultiAppCheckpointStore, MultiAppStepStatus, MultiAppTaskRecord, PerceptionSource,
    SupportedApp,
};
use son_windows::ui_automation::BoundingBox;
use son_windows::window::WindowBounds;
use son_windows::{UIElement, WindowInfo};
use tempfile::tempdir;

fn win(hwnd: isize, title: &str, proc_name: &str, class_name: &str) -> WindowInfo {
    WindowInfo {
        hwnd,
        title: title.to_string(),
        class_name: class_name.to_string(),
        pid: 100 + hwnd as u32,
        resolved_pid: 100 + hwnd as u32,
        process_name: proc_name.to_string(),
        executable_path: format!("C:\\Apps\\{proc_name}"),
        is_uwp_frame: false,
        bounds: WindowBounds {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        },
    }
}

fn btn(name: &str) -> UIElement {
    UIElement {
        automation_id: String::new(),
        name: name.to_string(),
        class_name: "Button".to_string(),
        control_type_id: 50_000,
        is_enabled: true,
        is_offscreen: false,
        supported_patterns: vec!["Invoke".to_string()],
        bounds: BoundingBox {
            left: 10,
            top: 10,
            right: 90,
            bottom: 40,
        },
    }
}

#[test]
fn detects_supported_apps_and_rejects_unsupported_explicitly() {
    assert_eq!(detect_supported_app("chrome.exe", "Docs - Google Chrome"), SupportedApp::ChromiumBrowser);
    assert_eq!(detect_supported_app("msedge.exe", "Home"), SupportedApp::ChromiumBrowser);
    assert_eq!(detect_supported_app("opera.exe", "Portal - Opera"), SupportedApp::ChromiumBrowser);
    assert_eq!(detect_supported_app("explorer.exe", "Documents"), SupportedApp::FileExplorer);
    assert_eq!(detect_supported_app("Notepad.exe", "notes.txt - Notepad"), SupportedApp::Notepad);
    assert_eq!(detect_supported_app("SON.Desktop.exe", "SON"), SupportedApp::SonDesktop);
    assert_eq!(detect_supported_app("randomgame.exe", "Game"), SupportedApp::Unsupported);
}

#[test]
fn unexpected_dialog_detector_catches_save_changes_win32_modal_and_error_prompts() {
    let modal = win(1, "Notepad", "Notepad.exe", "#32770");
    let alert1 = detect_unexpected_dialog(&modal, &[btn("Save"), btn("Don't Save"), btn("Cancel")]);
    assert!(alert1.is_some());
    assert!(alert1.unwrap().requires_user_decision);

    let title_err = win(2, "Error - Access Denied", "explorer.exe", "CabinetWClass");
    let alert2 = detect_unexpected_dialog(&title_err, &[btn("OK")]);
    assert!(alert2.is_some());

    let normal_np = win(3, "report.md - Notepad", "Notepad.exe", "Notepad");
    assert!(detect_unexpected_dialog(&normal_np, &[btn("Close")]).is_none());
}

#[test]
fn detects_app_closure_and_enforces_conservative_retry_policy() {
    let explorer = win(10, "Documents", "explorer.exe", "CabinetWClass");
    let np = win(20, "notes.txt - Notepad", "Notepad.exe", "Notepad");
    let other_np = win(21, "user_private.txt - Notepad", "Notepad.exe", "Notepad");
    assert!(check_target_app_alive(Some(20), SupportedApp::Notepad, &[explorer.clone(), np]).is_ok());

    let err = check_target_app_alive(Some(20), SupportedApp::Notepad, std::slice::from_ref(&explorer));
    assert!(err.is_err());
    assert!(err.unwrap_err().contains("No consequential input was re-sent"));

    // Security invariant: NEVER fall back to an unrelated open window of the same app when HWND is pinned.
    let err_other = check_target_app_alive(Some(20), SupportedApp::Notepad, &[explorer, other_np]);
    assert!(err_other.is_err());
    assert!(err_other.unwrap_err().contains("No consequential input was re-sent"));

    // Read-only retries once; consequential actions NEVER auto-retry.
    assert!(should_retry_step(ComputerUseCapability::InspectUiaTree, 0, 1));
    assert!(!should_retry_step(ComputerUseCapability::InspectUiaTree, 1, 1));
    assert!(!should_retry_step(ComputerUseCapability::EnterText, 0, 3));
    assert!(!should_retry_step(ComputerUseCapability::FileOperation, 0, 3));
    assert!(!should_retry_step(ComputerUseCapability::ClickControl, 0, 3));
}

#[test]
fn durable_checkpoints_persist_and_mark_incomplete_tasks_recovery_required_on_restart() {
    let dir = tempdir().expect("tempdir");
    let store = MultiAppCheckpointStore::open_in_live_db(dir.path()).expect("open store");

    let steps = build_multi_app_plan_steps("browser_explorer_notepad", Some("summary.md"));
    assert_eq!(steps.len(), 4);
    assert_eq!(steps[1].status, MultiAppStepStatus::WaitingForApproval);
    assert!(steps[1].requires_approval);

    let rec = MultiAppTaskRecord {
        task_id: new_multi_app_task_id(),
        workflow_id: "wf_v84".to_string(),
        workflow_kind: "browser_explorer_notepad".to_string(),
        goal: "Save summary and open in Notepad".to_string(),
        status: "waiting_for_approval".to_string(),
        approval_id: Some("appr_1".to_string()),
        current_step_index: 1,
        active_app: SupportedApp::ChromiumBrowser,
        foreground_window: "Portal".to_string(),
        perception_source: PerceptionSource::BrowserDom,
        target_path: Some("C:\\Temp\\summary.md".to_string()),
        target_hwnd: None,
        content_sha256: Some("abc".to_string()),
        payload_text: "# Summary".to_string(),
        approval_preview: Some("# Summary".to_string()),
        target_binding: None,
        transition_context: None,
        dialog_alert: None,
        recovery_note: None,
        steps,
        updated_at_utc: Utc::now().to_rfc3339(),
    };
    store.save(&rec).expect("save checkpoint");
    let live = store.latest().unwrap();
    assert_eq!(live.status, "waiting_for_approval");
    assert_eq!(live.payload_text, "# Summary");
    drop(store);

    // Reopen simulates crash/restart — MUST transition to recovery_required (no auto-replay)
    // and MUST NOT retain raw payload_text on disk.
    let store2 = MultiAppCheckpointStore::open_in_live_db(dir.path()).expect("reopen");
    assert_eq!(store2.count_recovery_required(), 1);
    let recovered = store2.latest().expect("latest");
    assert_eq!(recovered.status, "recovery_required");
    assert!(recovered.payload_text.is_empty());
    assert!(recovered.recovery_note.is_some());
    assert_eq!(recovered.steps[1].status, MultiAppStepStatus::NeedsUserIntervention);

    let cleared = store2.acknowledge_recovery().expect("ack");
    assert_eq!(cleared, 1);
    assert_eq!(store2.count_recovery_required(), 0);
}
