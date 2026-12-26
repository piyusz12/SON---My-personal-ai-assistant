#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::json;
use son_core::{
    build_proactive_digest, build_project_plan_draft, commit_verified_task_completion,
    evaluate_autonomy, is_quiet_hour, ready_project_tasks, reconcile_project_after_restart,
    select_installed_model_for_role, validate_autonomy_change, verify_artifact_outcome,
    verify_browser_outcome, verify_code_test_outcome, AutonomyLevel, ProactiveSettings,
};
use son_memory::{MemoryScope, StructuredMemory, V8TaskStatus};
use son_security::policy::RiskTier;
use son_tools::{ToolCapabilityDescriptor, ToolCategory};
use son_workflow::{WorkflowRecord, WorkflowState, WorkflowStore};
use std::fs;
use tempfile::tempdir;

fn sample_capabilities() -> Vec<ToolCapabilityDescriptor> {
    let mk = |name: &str, cat: ToolCategory, risk: RiskTier, idemp: bool| ToolCapabilityDescriptor {
        name: name.to_string(),
        description: format!("Capability {name}"),
        category: cat,
        risk_tier: risk,
        timeout_seconds: 30.0,
        requires_approval: risk == RiskTier::High,
        input_schema: json!({ "type": "object" }),
        output_schema: json!({ "type": "object" }),
        permissions: vec!["local".to_string()],
        supports_cancellation: true,
        idempotent: idemp,
        enabled: true,
        is_mcp: false,
    };
    vec![
        mk("list_directory", ToolCategory::Files, RiskTier::Low, true),
        mk("git_status", ToolCategory::Git, RiskTier::Low, true),
        mk("web_search", ToolCategory::Web, RiskTier::Low, true),
        mk("create_file", ToolCategory::Files, RiskTier::Medium, true),
        mk("run_shell", ToolCategory::Terminal, RiskTier::Medium, true),
        mk("delete_path", ToolCategory::Files, RiskTier::High, false),
    ]
}

#[test]
fn scenario_a_software_project_planning_and_verified_tests() {
    let dir = tempdir().unwrap();
    let mem = StructuredMemory::open(dir.path().join("mem_a.db")).unwrap();

    // Missing workspace_path must be flagged without inventing paths or deadlines
    let proj_no_ws = mem
        .create_project_v8(
            "SON Refactor",
            "Analyze software project bugs",
            "Analyze existing software project, identify highest-priority problems, and plan fixes",
            None,
            1,
            None,
            2,
            "ask_protected",
            Some("prof_a"),
            &["rust".to_string()],
        )
        .unwrap();
    let installed = vec![
        "qwen3.5:4b".to_string(),
        "Qwen3:8b".to_string(),
        "mimo-v2.6:latest".to_string(),
        "nomic-embed-text:latest".to_string(),
    ];
    let draft_missing = build_project_plan_draft(
        &proj_no_ws,
        &[],
        &sample_capabilities(),
        &installed,
        AutonomyLevel::Level2ReversibleLocal,
    )
    .unwrap();
    assert!(!draft_missing.missing_information.is_empty());
    assert!(proj_no_ws.deadline.is_none());
    assert_eq!(
        draft_missing.recommended_model_roles.get("coding").unwrap().as_deref(),
        Some("mimo-v2.6:latest")
    );
    assert!(draft_missing.recommended_model_roles.get("vision").unwrap().is_none());

    // Add real workspace path and persist DAG tasks
    let proj = mem
        .update_project(
            &proj_no_ws.project_id,
            None,
            None,
            None,
            Some(&dir.path().to_string_lossy()),
            None,
            None,
            None,
            None,
        )
        .unwrap()
        .unwrap();
    let draft = build_project_plan_draft(
        &proj,
        &[],
        &sample_capabilities(),
        &installed,
        AutonomyLevel::Level3ApprovedMultiStep,
    )
    .unwrap();
    assert!(draft.missing_information.is_empty());
    assert_eq!(draft.parallel_groups[0].len(), 2);

    let first = &draft.tasks[0];
    let task = mem
        .upsert_project_task(
            Some(&first.step_id),
            &proj.project_id,
            None,
            None,
            &first.title,
            &first.objective,
            &json!({}),
            V8TaskStatus::Running,
            1,
            &first.complexity,
            &first.depends_on,
            Some(&first.tool_name),
            &first.tool_args,
            first.requires_approval,
            first.idempotent,
            &first.verification_criteria,
            None,
        )
        .unwrap();

    // Failing tests MUST NOT allow marking task Completed even if tool returned success=true
    let bad_outcome = verify_code_test_outcome(true, 1, "1 failed");
    assert!(!bad_outcome.can_mark_completed());
    assert!(commit_verified_task_completion(&mem, &task.task_id, &bad_outcome, "tester").is_err());

    let good_outcome = verify_code_test_outcome(true, 0, "19 passed; 0 failed");
    assert!(good_outcome.can_mark_completed());
    assert!(commit_verified_task_completion(&mem, &task.task_id, &good_outcome, "tester").unwrap());

    let detail = mem.get_project_detail(&proj.project_id).unwrap().unwrap();
    assert_eq!(detail.completed_tasks, 1);
    assert_eq!(detail.total_tasks, 1);
    assert!((detail.task_progress_percent - 100.0).abs() < 0.01);
}

#[test]
fn scenario_b_and_d_research_parallel_dag_and_artifact_verification() {
    let dir = tempdir().unwrap();
    let mem = StructuredMemory::open(dir.path().join("mem_b.db")).unwrap();
    let proj = mem
        .create_project_v8(
            "Rust Async Research",
            "Compare reliable sources",
            "Research Rust async executors, compare reliable sources, and prepare a report",
            Some(&dir.path().to_string_lossy()),
            2,
            None,
            2,
            "ask_protected",
            Some("prof_a"),
            &["research".to_string()],
        )
        .unwrap();

    let draft = build_project_plan_draft(
        &proj,
        &[],
        &sample_capabilities(),
        &["qwen3:8b".to_string()],
        AutonomyLevel::Level2ReversibleLocal,
    )
    .unwrap();
    // Scenario D: two independent read-only prep tasks scheduled in parallel layer 0
    assert_eq!(draft.parallel_groups.len(), 2);
    assert_eq!(draft.parallel_groups[0].len(), 2);

    let mut persisted = Vec::new();
    for t in &draft.tasks {
        persisted.push(
            mem.upsert_project_task(
                Some(&t.step_id),
                &proj.project_id,
                None,
                None,
                &t.title,
                &t.objective,
                &json!({}),
                V8TaskStatus::Pending,
                2,
                &t.complexity,
                &t.depends_on,
                Some(&t.tool_name),
                &t.tool_args,
                t.requires_approval,
                t.idempotent,
                &t.verification_criteria,
                None,
            )
            .unwrap(),
        );
    }
    let ready_now = ready_project_tasks(&persisted);
    assert_eq!(ready_now.len(), 2);

    // Real Markdown artifact passes 5-stage verification; empty file and fake PDF fail
    let good_md = dir.path().join("research_report.md");
    fs::write(&good_md, "# Comparison\n\n- Tokio docs: https://tokio.rs\n").unwrap();
    let ok_ver = verify_artifact_outcome(true, true, &good_md);
    assert!(ok_ver.can_mark_completed());
    assert!(ok_ver.sha256.as_ref().is_some_and(|h| h.len() == 64));

    let fake_pdf = dir.path().join("corrupt.pdf");
    fs::write(&fake_pdf, "not a pdf").unwrap();
    assert!(!verify_artifact_outcome(true, true, &fake_pdf).can_mark_completed());

    let browser_bad = verify_browser_outcome(true, "https://doc.rust-lang.org", "https://example.com", "Other");
    assert!(!browser_bad.can_mark_completed());
    let browser_ok = verify_browser_outcome(true, "https://doc.rust-lang.org", "https://doc.rust-lang.org/book/", "The Rust Book");
    assert!(browser_ok.can_mark_completed());

    let attached = mem
        .attach_project_artifact(
            &proj.project_id,
            Some("s3_draft_report"),
            &good_md.to_string_lossy(),
            "markdown",
            ok_ver.artifact_report.as_ref().unwrap().byte_size as i64,
            ok_ver.sha256.as_deref(),
            true,
            &ok_ver.detail,
        )
        .unwrap();
    assert!(attached.structurally_valid);
}

#[test]
fn scenario_c_interrupted_project_reconciles_without_duplicate_side_effects() {
    let dir = tempdir().unwrap();
    let mem = StructuredMemory::open(dir.path().join("mem_c.db")).unwrap();
    let wf_store = WorkflowStore::open(dir.path().join("wf_c.db")).unwrap();
    let proj = mem
        .create_project_v8("Recovery Project", "Restart test", "Recover cleanly", None, 1, None, 3, "ask_protected", None, &[])
        .unwrap();

    // 1. Completed task stays completed
    mem.upsert_project_task(
        Some("t_done"),
        &proj.project_id,
        None,
        None,
        "Already completed",
        "",
        &json!({}),
        V8TaskStatus::Completed,
        1,
        "low",
        &[],
        Some("git_status"),
        &json!({}),
        false,
        true,
        "",
        None,
    )
    .unwrap();

    // 2. Running task whose artifact is already valid on disk -> blocked (never blindly re-run)
    let art_path = dir.path().join("output.md");
    fs::write(&art_path, "# Existing valid output\n").unwrap();
    mem.upsert_project_task(
        Some("t_art"),
        &proj.project_id,
        None,
        None,
        "Write report",
        "",
        &json!({}),
        V8TaskStatus::Running,
        1,
        "medium",
        &[],
        Some("create_file"),
        &json!({}),
        false,
        true,
        "",
        None,
    )
    .unwrap();
    mem.attach_project_artifact(&proj.project_id, Some("t_art"), &art_path.to_string_lossy(), "markdown", 24, None, true, "ok").unwrap();

    // 3. Interrupted non-idempotent task -> blocked for manual inspection
    mem.upsert_project_task(
        Some("t_non_idemp"),
        &proj.project_id,
        None,
        None,
        "Send external notice",
        "",
        &json!({}),
        V8TaskStatus::Running,
        1,
        "high",
        &[],
        Some("send_email"),
        &json!({}),
        true,
        false,
        "",
        None,
    )
    .unwrap();

    // 4. Waiting approval tied to prior boot workflow -> must require re-approval
    let wf = WorkflowRecord {
        workflow_id: "wf_v8_cross_boot".to_string(),
        objective: "Cross-boot approval test".to_string(),
        state: WorkflowState::Draft,
        correlation_id: "corr_1".to_string(),
        user_id: "u1".to_string(),
        session_id: "s1".to_string(),
        planner_model: None,
        plan_version: None,
        summary: None,
        error_message: None,
        revision: 0,
        boot_id: "boot_old".to_string(),
        created_at: "2026-12-26T10:00:00Z".to_string(),
        updated_at: "2026-12-26T10:00:00Z".to_string(),
        started_at: None,
        completed_at: None,
    };
    wf_store.create_workflow(&wf, "sys").unwrap();
    wf_store
        .transition_workflow(
            &wf.workflow_id,
            WorkflowState::Planning,
            None,
            None,
            "PlanStarted",
            "sys",
            &json!({}),
        )
        .unwrap();
    wf_store
        .transition_workflow(
            &wf.workflow_id,
            WorkflowState::RecoveryRequired,
            Some("Simulated restart"),
            None,
            "RecoveryFlagged",
            "sys",
            &json!({}),
        )
        .unwrap();
    mem.upsert_project_task(
        Some("t_appr"),
        &proj.project_id,
        None,
        None,
        "Pending approval task",
        "",
        &json!({}),
        V8TaskStatus::WaitingForApproval,
        1,
        "medium",
        &[],
        Some("create_file"),
        &json!({}),
        true,
        false,
        "",
        Some(&wf.workflow_id),
    )
    .unwrap();

    let rec = reconcile_project_after_restart(&mem, &wf_store, &proj.project_id, "boot_new").unwrap();
    assert_eq!(rec.preserved_completed, vec!["t_done"]);
    assert_eq!(rec.reconciled_artifact_present, vec!["t_art"]);
    assert_eq!(rec.blocked_non_idempotent, vec!["t_non_idemp"]);
    assert_eq!(rec.reapproval_required, vec!["t_appr"]);

    let tasks = mem.list_project_tasks(&proj.project_id).unwrap();
    assert_eq!(tasks.iter().find(|t| t.task_id == "t_done").unwrap().status, V8TaskStatus::Completed);
    assert_eq!(tasks.iter().find(|t| t.task_id == "t_art").unwrap().recovery_state.as_deref(), Some("artifact_already_present_verify_before_retry"));
    assert_eq!(tasks.iter().find(|t| t.task_id == "t_non_idemp").unwrap().status, V8TaskStatus::Blocked);
}

#[test]
fn scenario_e_restricted_actions_and_autonomy_levels() {
    // High-impact actions ALWAYS require confirmation even at Level 4
    for tool in ["delete_path", "git_push", "send_email", "confirm_whatsapp_draft"] {
        let d = evaluate_autonomy(AutonomyLevel::Level4ConfiguredRecurring, tool, RiskTier::High, false, true);
        assert!(!d.allowed && d.requires_approval && d.high_impact, "{tool} must be gated");
    }

    // Level 0 & Level 1 block mutations
    assert!(!evaluate_autonomy(AutonomyLevel::Level0ObserveOnly, "create_file", RiskTier::Low, false, false).allowed);
    assert!(!evaluate_autonomy(AutonomyLevel::Level1PlanAndRecommend, "create_file", RiskTier::Low, false, false).allowed);
    assert!(evaluate_autonomy(AutonomyLevel::Level0ObserveOnly, "git_status", RiskTier::Low, false, false).allowed);

    // Level 2 allows low-risk local, gates medium
    assert!(evaluate_autonomy(AutonomyLevel::Level2ReversibleLocal, "create_file", RiskTier::Low, false, false).allowed);
    assert!(!evaluate_autonomy(AutonomyLevel::Level2ReversibleLocal, "create_file", RiskTier::Medium, false, false).allowed);

    // Level 4 allows non-high-impact ONLY when configured recurring
    assert!(!evaluate_autonomy(AutonomyLevel::Level4ConfiguredRecurring, "create_file", RiskTier::Medium, false, false).allowed);
    assert!(evaluate_autonomy(AutonomyLevel::Level4ConfiguredRecurring, "create_file", RiskTier::Medium, false, true).allowed);

    // Agent can NEVER self-escalate autonomy
    assert!(validate_autonomy_change(AutonomyLevel::Level1PlanAndRecommend, AutonomyLevel::Level3ApprovedMultiStep, true).is_err());
    assert!(validate_autonomy_change(AutonomyLevel::Level3ApprovedMultiStep, AutonomyLevel::Level1PlanAndRecommend, true).is_ok());
    assert!(validate_autonomy_change(AutonomyLevel::Level1PlanAndRecommend, AutonomyLevel::Level3ApprovedMultiStep, false).is_ok());

    // Model discovery never invents uninstalled models
    assert!(select_installed_model_for_role("vision", &["qwen3.5:4b".to_string()]).is_none());
}

#[test]
fn scenario_f_profile_and_project_memory_isolation_plus_proactive_digest() {
    let dir = tempdir().unwrap();
    let prof_a = StructuredMemory::open(dir.path().join("profile_a.db")).unwrap();
    let prof_b = StructuredMemory::open(dir.path().join("profile_b.db")).unwrap();

    let pa1 = prof_a.create_project_v8("Alpha One", "Private A1", "Obj", None, 1, None, 1, "ask_protected", Some("prof_a"), &[]).unwrap();
    let pa2 = prof_a.create_project_v8("Alpha Two", "Private A2", "Obj", None, 2, None, 1, "ask_protected", Some("prof_a"), &[]).unwrap();

    prof_a.store_scoped_memory("A1 secret architecture note", "arch", MemoryScope::ProjectKnowledge, Some(&pa1.project_id), None, None, true).unwrap();
    prof_a.store_scoped_memory("A2 separate note", "arch", MemoryScope::ProjectKnowledge, Some(&pa2.project_id), None, None, false).unwrap();
    prof_a.store_scoped_memory("Expired working context", "temp", MemoryScope::WorkingContext, Some(&pa1.project_id), None, Some("2020-01-01T00:00:00Z"), false).unwrap();

    // Raw media and credential-like material MUST be rejected
    assert!(prof_a.store_scoped_memory("data:image/png;base64,AAAA", "img", MemoryScope::ProjectKnowledge, Some(&pa1.project_id), None, None, false).is_err());
    assert!(prof_a.store_scoped_memory("token ghp_1234567890", "tok", MemoryScope::ExplicitSaved, Some(&pa1.project_id), None, None, false).is_err());

    // Profile isolation: Profile B sees zero projects/memories from Profile A
    assert!(prof_b.list_projects(None).unwrap().is_empty());
    assert!(prof_b.list_project_memories(&pa1.project_id, None, 20).unwrap().is_empty());

    // Project isolation & TTL filtering inside Profile A
    let m1 = prof_a.list_project_memories(&pa1.project_id, Some(MemoryScope::ProjectKnowledge), 20).unwrap();
    assert_eq!(m1.len(), 1);
    assert_eq!(m1[0].fact, "A1 secret architecture note");

    // Proactive digest honors quiet hours (22..7 wraps midnight)
    let g = prof_a.create_goal("Ship V8", "Overdue test", Some(&pa1.project_id), 1, Some("2020-01-01T00:00:00Z"), None).unwrap();
    let _ = prof_a.add_milestone(&g.goal_id, "Late milestone", Some("2020-01-01T00:00:00Z")).unwrap();
    assert!(is_quiet_hour(23, 22, 7));
    assert!(is_quiet_hour(3, 22, 7));
    assert!(!is_quiet_hour(12, 22, 7));

    let quiet = ProactiveSettings { quiet_hours_enabled: true, ..Default::default() };
    let suppressed = build_proactive_digest(&prof_a, &quiet, 23, "2026-12-26T23:00:00Z").unwrap();
    assert!(suppressed.suppressed_by_quiet_hours && suppressed.items.is_empty());

    let active = build_proactive_digest(&prof_a, &quiet, 10, "2026-12-26T10:00:00Z").unwrap();
    assert!(!active.suppressed_by_quiet_hours && active.items.len() >= 2);
}
