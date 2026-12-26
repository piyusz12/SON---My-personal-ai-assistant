#![allow(clippy::expect_used, clippy::unwrap_used)]

//! SON V8.4.1 — Action-Specific ApprovalManager Security Regression Suite (17 invariants).
//!
//! Tests:
//!  1. Valid approved click binding succeeds once.
//!  2. Valid approved text-entry binding succeeds once (digest-only, zero plaintext stored).
//!  3. Click on a different HWND is rejected.
//!  4. Click on a different application / process is rejected.
//!  5. Click on a different UIA element identity is rejected.
//!  6. Changed text payload is rejected.
//!  7. Changed operation parameters / task / workflow are rejected.
//!  8. Expired ticket is rejected.
//!  9. Reused ticket is rejected (replay protection).
//! 10. Revoked ticket is rejected.
//! 11. Invalid HMAC / tampered binding is rejected.
//! 12. Closed pinned application window is rejected (no fallback to unrelated window).
//! 13. Destroyed, changed, or ambiguous UIA element is rejected.
//! 14. Kill Switch revokes pending and unconsumed approved computer-action approvals.
//! 15. Backend restart invalidates pending action approvals and clears raw payloads.
//! 16. Concurrent replay attempts (20 threads) cannot execute twice.
//! 17. Unauthenticated Named Pipe IPC calls cannot execute click/enter_text when token is set.

use chrono::Utc;
use serde_json::json;
use son_config::SonConfig;
use son_core::{
    check_target_app_alive, new_multi_app_task_id, resolve_exact_uia_element, sha256_hex_str,
    ComputerActionTarget, HostAgent, MultiAppCheckpointStore, MultiAppStepStatus,
    MultiAppTaskRecord, PerceptionSource, SonOrchestrator, SupportedApp,
};
use son_ipc::{serve_named_pipe, ProtocolDispatcher};
use son_security::audit::canonical_args_hash;
use son_security::{ApprovalManager, ApprovalStatus, IdentityManager, RiskTier};
use son_windows::ui_automation::BoundingBox;
use son_windows::window::WindowBounds;
use son_windows::{UIElement, WindowInfo};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::ClientOptions;
use tokio_util::sync::CancellationToken;

fn win(hwnd: isize, title: &str, proc_name: &str, pid: u32) -> WindowInfo {
    WindowInfo {
        hwnd,
        title: title.to_string(),
        class_name: "Notepad".to_string(),
        pid,
        resolved_pid: pid,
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

fn btn(aid: &str, name: &str, enabled: bool) -> UIElement {
    UIElement {
        automation_id: aid.to_string(),
        name: name.to_string(),
        class_name: "Button".to_string(),
        control_type_id: 50_000,
        is_enabled: enabled,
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

fn click_target(hwnd: isize, pid: u32, proc_name: &str, aid: &str, name: &str) -> ComputerActionTarget {
    ComputerActionTarget {
        operation: "computer.click_element".to_string(),
        task_id: "task_v841".to_string(),
        workflow_id: "wf_v841".to_string(),
        app_kind: son_core::detect_supported_app(proc_name, ""),
        process_name: proc_name.to_string(),
        resolved_pid: pid,
        hwnd,
        automation_id: aid.to_string(),
        element_name: name.to_string(),
        control_type_id: 50_000,
        element_class_name: "Button".to_string(),
        selector_automation_id: Some(aid.to_string()),
        selector_name: Some(name.to_string()),
        text_sha256: None,
        text_len: None,
        params_sha256: canonical_args_hash(&json!({})),
    }
}

fn text_target(hwnd: isize, pid: u32, text: &str) -> ComputerActionTarget {
    ComputerActionTarget {
        operation: "computer.enter_text".to_string(),
        task_id: "task_v841".to_string(),
        workflow_id: "wf_v841".to_string(),
        app_kind: SupportedApp::Notepad,
        process_name: "Notepad.exe".to_string(),
        resolved_pid: pid,
        hwnd,
        automation_id: String::new(),
        element_name: String::new(),
        control_type_id: 0,
        element_class_name: String::new(),
        selector_automation_id: None,
        selector_name: None,
        text_sha256: Some(sha256_hex_str(text)),
        text_len: Some(text.len()),
        params_sha256: canonical_args_hash(&json!({})),
    }
}

#[test]
fn sec_01_valid_approved_click_succeeds() {
    let id = IdentityManager::new();
    let mgr = ApprovalManager::new(120.0);
    let target = click_target(101, 2001, "Notepad.exe", "BtnSave", "Save");
    let args = target.to_canonical_approval_args();
    let live_win = win(101, "notes.txt - Notepad", "Notepad.exe", 2001);
    let live_el = btn("BtnSave", "Save", true);
    assert!(target.validate_live_target(&live_win, Some(&live_el)).is_ok());
    let req = mgr.create_request(
        "computer.click_element",
        &args,
        "sess_ok",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    mgr.resolve_request(&req.approval_id, true, "primary_user", &id, None)
        .unwrap();
    assert!(mgr
        .verify_and_consume(
            &req.approval_id,
            &args,
            Some("computer.click_element"),
            Some("sess_ok"),
            Some("primary_user"),
            None,
        )
        .is_ok());
}

#[test]
fn sec_02_valid_approved_text_entry_succeeds_without_plaintext_in_ticket() {
    let id = IdentityManager::new();
    let mgr = ApprovalManager::new(120.0);
    let secret = "SuperSecret!Passphrase-987";
    let target = text_target(102, 2002, secret);
    let args = target.to_canonical_approval_args();
    // Raw sensitive text must never appear in canonical ApprovalManager arguments.
    assert!(!args.to_string().contains(secret));
    let req = mgr.create_request(
        "computer.enter_text",
        &args,
        "sess_ok",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    mgr.resolve_request(&req.approval_id, true, "primary_user", &id, None)
        .unwrap();
    assert!(mgr
        .verify_and_consume(
            &req.approval_id,
            &args,
            Some("computer.enter_text"),
            Some("sess_ok"),
            Some("primary_user"),
            None,
        )
        .is_ok());
}

#[test]
fn sec_03_to_07_mismatched_hwnd_app_element_text_and_params_rejected() {
    let id = IdentityManager::new();
    let mgr = ApprovalManager::new(120.0);

    let click_t = click_target(101, 2001, "Notepad.exe", "BtnSave", "Save");
    let click_req = mgr.create_request(
        "computer.click_element",
        &click_t.to_canonical_approval_args(),
        "sess_1",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    mgr.resolve_request(&click_req.approval_id, true, "primary_user", &id, None)
        .unwrap();

    // 3. Different HWND
    let diff_hwnd = click_target(999, 2001, "Notepad.exe", "BtnSave", "Save");
    assert!(mgr
        .verify_and_consume(
            &click_req.approval_id,
            &diff_hwnd.to_canonical_approval_args(),
            Some("computer.click_element"),
            Some("sess_1"),
            Some("primary_user"),
            None,
        )
        .is_err());

    // 4. Different app / process
    let diff_app = click_target(101, 2001, "chrome.exe", "BtnSave", "Save");
    assert!(mgr
        .verify_and_consume(
            &click_req.approval_id,
            &diff_app.to_canonical_approval_args(),
            Some("computer.click_element"),
            Some("sess_1"),
            Some("primary_user"),
            None,
        )
        .is_err());

    // 5. Different UIA element
    let diff_el = click_target(101, 2001, "Notepad.exe", "BtnDelete", "Delete");
    assert!(mgr
        .verify_and_consume(
            &click_req.approval_id,
            &diff_el.to_canonical_approval_args(),
            Some("computer.click_element"),
            Some("sess_1"),
            Some("primary_user"),
            None,
        )
        .is_err());

    // 6. Changed text payload
    let txt_t = text_target(102, 2002, "Hello approved");
    let txt_req = mgr.create_request(
        "computer.enter_text",
        &txt_t.to_canonical_approval_args(),
        "sess_1",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    mgr.resolve_request(&txt_req.approval_id, true, "primary_user", &id, None)
        .unwrap();
    let changed_txt = text_target(102, 2002, "Hello TAMPERED");
    assert!(mgr
        .verify_and_consume(
            &txt_req.approval_id,
            &changed_txt.to_canonical_approval_args(),
            Some("computer.enter_text"),
            Some("sess_1"),
            Some("primary_user"),
            None,
        )
        .is_err());

    // 7. Changed operation parameters / task_id
    let mut changed_params = txt_t.clone();
    changed_params.params_sha256 = canonical_args_hash(&json!({ "force": true }));
    assert!(mgr
        .verify_and_consume(
            &txt_req.approval_id,
            &changed_params.to_canonical_approval_args(),
            Some("computer.enter_text"),
            Some("sess_1"),
            Some("primary_user"),
            None,
        )
        .is_err());
    let mut changed_task = txt_t;
    changed_task.task_id = "other_task".to_string();
    assert!(mgr
        .verify_and_consume(
            &txt_req.approval_id,
            &changed_task.to_canonical_approval_args(),
            Some("computer.enter_text"),
            Some("sess_1"),
            Some("primary_user"),
            None,
        )
        .is_err());
}

#[test]
fn sec_08_to_11_expired_reused_revoked_and_invalid_hmac_rejected() {
    let id = IdentityManager::new();
    let mgr = ApprovalManager::new(120.0);
    let target = click_target(101, 2001, "Notepad.exe", "BtnOk", "OK");
    let args = target.to_canonical_approval_args();

    // 8. Expired ticket
    let exp = mgr.create_request(
        "computer.click_element",
        &args,
        "sess_1",
        "primary_user",
        RiskTier::High,
        Some(0.05),
        None,
    );
    mgr.resolve_request(&exp.approval_id, true, "primary_user", &id, None)
        .unwrap();
    thread::sleep(Duration::from_millis(80));
    assert!(mgr
        .verify_and_consume(&exp.approval_id, &args, None, None, None, None)
        .expect_err("expired must fail")
        .contains("expired"));

    // 9. Reused ticket (replay)
    let once = mgr.create_request(
        "computer.click_element",
        &args,
        "sess_1",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    mgr.resolve_request(&once.approval_id, true, "primary_user", &id, None)
        .unwrap();
    assert!(mgr
        .verify_and_consume(&once.approval_id, &args, None, None, None, None)
        .is_ok());
    assert!(mgr
        .verify_and_consume(&once.approval_id, &args, None, None, None, None)
        .expect_err("replay must fail")
        .contains("Replay"));

    // 10. Revoked ticket
    let rev = mgr.create_request(
        "computer.click_element",
        &args,
        "sess_1",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    mgr.resolve_request(&rev.approval_id, true, "primary_user", &id, None)
        .unwrap();
    mgr.cancel_request(&rev.approval_id, "user").unwrap();
    assert!(mgr
        .verify_and_consume(&rev.approval_id, &args, None, None, None, None)
        .expect_err("revoked must fail")
        .contains("cancelled"));

    // 11. Invalid HMAC / cross-tool binding mismatch
    let wrong_tool = mgr.create_request(
        "computer.enter_text",
        &args,
        "sess_1",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    mgr.resolve_request(&wrong_tool.approval_id, true, "primary_user", &id, None)
        .unwrap();
    assert!(mgr
        .verify_and_consume(
            &wrong_tool.approval_id,
            &args,
            Some("computer.click_element"),
            Some("sess_1"),
            Some("primary_user"),
            None,
        )
        .is_err());
}

#[test]
fn sec_12_and_13_closed_app_and_changed_or_ambiguous_uia_element_rejected() {
    let np1 = win(101, "target.txt - Notepad", "Notepad.exe", 2001);
    let np_other = win(102, "user_other.txt - Notepad", "Notepad.exe", 2002);

    // 12. Closed pinned HWND fails closed — never substitutes np_other
    let err = check_target_app_alive(Some(101), SupportedApp::Notepad, &[np_other]).unwrap_err();
    assert!(err.contains("No consequential input was re-sent"));

    // 13. Destroyed, changed, disabled, or ambiguous UIA control rejected
    let ok_el = btn("BtnSave", "Save", true);
    let target = click_target(101, 2001, "Notepad.exe", "BtnSave", "Save");
    assert!(target.validate_live_target(&np1, Some(&ok_el)).is_ok());

    let renamed = btn("BtnSave", "Save As Dangerous", true);
    assert!(target.validate_live_target(&np1, Some(&renamed)).is_err());

    let disabled = btn("BtnSave", "Save", false);
    assert!(target.validate_live_target(&np1, Some(&disabled)).is_err());

    assert!(resolve_exact_uia_element(&[btn("Other", "Save Copy", true)], Some("BtnSave"), None).is_err());
    assert!(resolve_exact_uia_element(&[btn("A", "OK", true), btn("B", "OK", true)], None, Some("OK")).is_err());
    assert!(resolve_exact_uia_element(&[disabled], Some("BtnSave"), None).is_err());
}

#[test]
fn sec_14_kill_switch_revokes_pending_and_approved_computer_actions() {
    let id = IdentityManager::new();
    let mgr = ApprovalManager::new(120.0);
    let args = click_target(101, 2001, "Notepad.exe", "Btn", "Run").to_canonical_approval_args();
    let pending = mgr.create_request(
        "computer.click_element",
        &args,
        "sess_1",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    let approved = mgr.create_request(
        "computer.enter_text",
        &args,
        "sess_1",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    assert_eq!(
        mgr.resolve_request(&approved.approval_id, true, "primary_user", &id, None)
            .unwrap(),
        ApprovalStatus::Approved
    );
    assert_eq!(mgr.revoke_by_prefix("computer.", "kill_switch"), 2);
    assert!(mgr
        .resolve_request(&pending.approval_id, true, "primary_user", &id, None)
        .is_err());
    assert!(mgr
        .verify_and_consume(&approved.approval_id, &args, None, None, None, None)
        .is_err());
}

#[test]
fn sec_15_restart_invalidates_pending_approvals_and_clears_payloads() {
    let id = IdentityManager::new();
    let mgr1 = ApprovalManager::new(120.0);
    let target = text_target(101, 2001, "sensitive payload");
    let args = target.to_canonical_approval_args();
    let req = mgr1.create_request(
        "computer.enter_text",
        &args,
        "sess_1",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    mgr1.resolve_request(&req.approval_id, true, "primary_user", &id, None)
        .unwrap();
    drop(mgr1);

    // Simulated restart: fresh ApprovalManager has new ephemeral CSPRNG key and empty map.
    let mgr2 = ApprovalManager::new(120.0);
    assert!(mgr2
        .verify_and_consume(&req.approval_id, &args, None, None, None, None)
        .is_err());

    let dir = tempdir().unwrap();
    let store1 = MultiAppCheckpointStore::open_in_live_db(dir.path()).unwrap();
    let rec = MultiAppTaskRecord {
        task_id: new_multi_app_task_id(),
        workflow_id: "wf_r".to_string(),
        workflow_kind: "cross_app_transfer".to_string(),
        goal: "transfer".to_string(),
        status: "waiting_for_approval".to_string(),
        approval_id: Some(req.approval_id),
        current_step_index: 1,
        active_app: SupportedApp::Notepad,
        foreground_window: "target".to_string(),
        perception_source: PerceptionSource::WindowsUia,
        target_path: None,
        target_hwnd: Some(101),
        content_sha256: Some(sha256_hex_str("sensitive payload")),
        payload_text: "sensitive payload".to_string(),
        approval_preview: Some("sensitive...".to_string()),
        target_binding: Some(target),
        transition_context: None,
        dialog_alert: None,
        recovery_note: None,
        steps: vec![son_core::MultiAppStepRecord {
            index: 1,
            app_kind: SupportedApp::Notepad,
            capability: son_core::ComputerUseCapability::EnterText,
            tool_name: "computer.enter_text".to_string(),
            description: "enter".to_string(),
            perception_source: PerceptionSource::WindowsUia,
            requires_approval: true,
            status: MultiAppStepStatus::WaitingForApproval,
            retry_count: 0,
            max_retries: 0,
            verified: false,
            evidence: None,
            error_reason: None,
            updated_at_ms: 1,
        }],
        updated_at_utc: Utc::now().to_rfc3339(),
    };
    store1.save(&rec).unwrap();
    drop(store1);

    let store2 = MultiAppCheckpointStore::open_in_live_db(dir.path()).unwrap();
    let recovered = store2.latest().unwrap();
    assert_eq!(recovered.status, "recovery_required");
    assert!(recovered.payload_text.is_empty());
    assert!(recovered.approval_preview.is_none());
}

#[test]
fn sec_16_concurrent_replay_allows_exactly_one_execution() {
    let id = IdentityManager::new();
    let mgr = Arc::new(ApprovalManager::new(120.0));
    let args = click_target(101, 2001, "Notepad.exe", "Btn", "Go").to_canonical_approval_args();
    let req = mgr.create_request(
        "computer.click_element",
        &args,
        "sess_1",
        "primary_user",
        RiskTier::High,
        None,
        None,
    );
    mgr.resolve_request(&req.approval_id, true, "primary_user", &id, None)
        .unwrap();

    let mut handles = Vec::new();
    for _ in 0..20 {
        let m = Arc::clone(&mgr);
        let aid = req.approval_id.clone();
        let a = args.clone();
        handles.push(thread::spawn(move || {
            m.verify_and_consume(
                &aid,
                &a,
                Some("computer.click_element"),
                Some("sess_1"),
                Some("primary_user"),
                None,
            )
            .is_ok()
        }));
    }
    let wins = handles.into_iter().filter_map(|h| h.join().ok()).filter(|&ok| ok).count();
    assert_eq!(wins, 1);
}

#[tokio::test]
async fn sec_17_unauthenticated_named_pipe_cannot_execute_click_or_enter_text() {
    let dir = tempdir().unwrap();
    std::env::set_var("SON_IPC_TOKEN", "tok_v841_secret_guard");
    let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
    let events = Arc::new(son_runtime::EventBus::new(32));
    let orch = SonOrchestrator::bootstrap(cfg, events).unwrap();
    let disp = Arc::new(ProtocolDispatcher::new(Arc::new(HostAgent::new(orch))));
    let pipe = format!(r"\\.\pipe\son_v841_auth_{}", uuid::Uuid::new_v4().simple());
    let shutdown = CancellationToken::new();
    let srv_pipe = pipe.clone();
    let srv_shutdown = shutdown.clone();
    let srv = tokio::spawn(async move {
        let _ = serve_named_pipe(srv_pipe, 1024 * 1024, disp, srv_shutdown).await;
    });

    tokio::time::sleep(Duration::from_millis(120)).await;
    let mut client = ClientOptions::new().open(&pipe).unwrap();

    for action in ["computer.click_element", "computer.enter_text"] {
        let body = serde_json::to_vec(&json!({
            "protocol_version": "1.0",
            "message_id": "m1",
            "request_id": "r1",
            "message_type": "REQUEST",
            "action": action,
            "payload": { "window_query": "Notepad", "text": "evil", "approval_id": "fake" }
        }))
        .unwrap();
        let len = (body.len() as u32).to_be_bytes();
        client.write_all(&len).await.unwrap();
        client.write_all(&body).await.unwrap();
        client.flush().await.unwrap();

        let mut hdr = [0u8; 4];
        client.read_exact(&mut hdr).await.unwrap();
        let rlen = u32::from_be_bytes(hdr) as usize;
        let mut buf = vec![0u8; rlen];
        client.read_exact(&mut buf).await.unwrap();
        let resp: serde_json::Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(resp["payload"]["status"], "UNAUTHORIZED");
    }

    shutdown.cancel();
    let _ = srv.await;
    std::env::remove_var("SON_IPC_TOKEN");
}
