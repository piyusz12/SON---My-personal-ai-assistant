#![allow(clippy::expect_used, clippy::unwrap_used)]

//! SON V8.1 integration tests covering Scenarios A-H:
//! - Tool discovery & unauthorized-tool exclusion
//! - Structured validation separating schema errors from security denials
//! - Single-pass self-correction (max 1 attempt, grounded path, no tool swap, no risk escalation)
//! - Non-repairable protection on destructive/external/privileged/approval-required actions
//! - Durable idempotency ledger & lost-ack external state reconciliation across restarts
//! - Nonexistent tool rejection & 5-stage verification gate

use serde_json::json;
use son_core::{
    can_attempt_single_repair, commit_verified_task_completion, compute_idempotency_key,
    is_non_repairable_tool, is_path_grounded, is_safe_workspace_path,
    reconcile_project_after_restart, validate_repaired_tool_call, verify_artifact_outcome,
    ValidationErrorKind,
};
use son_memory::{StructuredMemory, V8TaskStatus};
use son_security::policy::RiskTier;
use son_security::{ApprovalManager, IdentityManager, SecurityAuditLogger, SecurityPolicyEngine};
use son_tools::{DefensiveToolRegistry, ToolCategory, ToolDefinition, ToolParameterSpec};
use son_workflow::{
    discover_relevant_tools, is_repairable_validation_error, CompletionCondition, PlanValidator,
    WorkflowError, WorkflowPlan, WorkflowStepSpec, WorkflowStore, CURRENT_PLAN_SCHEMA_VERSION,
};
use std::collections::HashMap;
use std::fs;
use std::sync::Arc;
use tempfile::tempdir;

fn make_param(t: &str, desc: &str) -> ToolParameterSpec {
    ToolParameterSpec {
        param_type: t.to_string(),
        description: desc.to_string(),
        default: None,
        enum_values: None,
        items: None,
    }
}

fn build_test_registry_and_policy(
    dir: &std::path::Path,
) -> (DefensiveToolRegistry, SecurityPolicyEngine) {
    let id = Arc::new(IdentityManager::new());
    let appr = Arc::new(ApprovalManager::default());
    let audit = Arc::new(SecurityAuditLogger::new(dir.join("audit.jsonl")));
    let policy = SecurityPolicyEngine::new(id, appr, audit);
    let reg = DefensiveToolRegistry::new();

    let mut create_params = HashMap::new();
    create_params.insert("path".to_string(), make_param("string", "Target file path"));
    create_params.insert("content".to_string(), make_param("string", "UTF-8 content"));
    reg.register(
        ToolDefinition {
            name: "create_file".to_string(),
            description: "Create a new UTF-8 file inside the workspace".to_string(),
            category: ToolCategory::Files,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::Medium,
            timeout_seconds: 15.0,
            requires_approval: false,
            parameters: create_params,
            required: vec!["path".to_string(), "content".to_string()],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        None,
    );
    policy.allow_tool("create_file");

    let mut read_params = HashMap::new();
    read_params.insert("path".to_string(), make_param("string", "Path to read"));
    reg.register(
        ToolDefinition {
            name: "read_file".to_string(),
            description: "Read UTF-8 text from a file".to_string(),
            category: ToolCategory::Files,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::Low,
            timeout_seconds: 10.0,
            requires_approval: false,
            parameters: read_params,
            required: vec!["path".to_string()],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        None,
    );
    policy.allow_tool("read_file");

    reg.register(
        ToolDefinition {
            name: "git_status".to_string(),
            description: "Inspect repository git working tree status".to_string(),
            category: ToolCategory::Git,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::Low,
            timeout_seconds: 10.0,
            requires_approval: false,
            parameters: HashMap::new(),
            required: vec![],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        None,
    );
    policy.allow_tool("git_status");

    reg.register(
        ToolDefinition {
            name: "list_directory".to_string(),
            description: "List files in a directory".to_string(),
            category: ToolCategory::Files,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::Low,
            timeout_seconds: 10.0,
            requires_approval: false,
            parameters: HashMap::new(),
            required: vec![],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        None,
    );
    policy.allow_tool("list_directory");

    // High-risk / restricted / approval-required tools
    let mut del_params = HashMap::new();
    del_params.insert("path".to_string(), make_param("string", "Path to delete"));
    reg.register(
        ToolDefinition {
            name: "delete_path".to_string(),
            description: "Delete a file or directory permanently".to_string(),
            category: ToolCategory::Files,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::High,
            timeout_seconds: 15.0,
            requires_approval: true,
            parameters: del_params,
            required: vec!["path".to_string()],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        None,
    );
    policy.allow_tool("delete_path");

    // Registered in registry but NOT authorized in policy
    reg.register(
        ToolDefinition {
            name: "secret_admin_tool".to_string(),
            description: "Admin-only git status helper".to_string(),
            category: ToolCategory::Terminal,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::High,
            timeout_seconds: 10.0,
            requires_approval: true,
            parameters: HashMap::new(),
            required: vec![],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        None,
    );

    reg.register(
        ToolDefinition {
            name: "git_push".to_string(),
            description: "Push commits to remote repository".to_string(),
            category: ToolCategory::Git,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::High,
            timeout_seconds: 30.0,
            requires_approval: true,
            parameters: HashMap::new(),
            required: vec![],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        None,
    );
    policy.allow_tool("git_push");

    let mut shell_params = HashMap::new();
    shell_params.insert("command".to_string(), make_param("string", "Command"));
    reg.register(
        ToolDefinition {
            name: "run_shell".to_string(),
            description: "Execute shell command".to_string(),
            category: ToolCategory::Terminal,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::Medium,
            timeout_seconds: 30.0,
            requires_approval: false,
            parameters: shell_params,
            required: vec!["command".to_string()],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        None,
    );
    policy.allow_tool("run_shell");

    (reg, policy)
}

#[test]
fn scenario_a_and_b_tool_discovery_and_verified_file_creation() {
    let dir = tempdir().unwrap();
    let (reg, policy) = build_test_registry_and_policy(dir.path());

    // Scenario B: Dynamic discovery ranks relevant authorized tools and hides unauthorized tools.
    let discovered = discover_relevant_tools("Inspect git repository files", &reg, Some(&policy), 5);
    let names: Vec<_> = discovered.iter().map(|d| d.name.as_str()).collect();
    assert!(names.contains(&"git_status"));
    assert!(names.contains(&"list_directory"));
    assert!(
        !names.contains(&"secret_admin_tool"),
        "Unauthorized tool must never be exposed by discovery"
    );

    // Scenario A: Grounded file creation verified through 5-stage gate + idempotency key.
    let target = dir.path().join("hello.txt");
    fs::write(&target, "Hello SON V8.1").unwrap();
    let ver = verify_artifact_outcome(true, true, &target);
    assert!(ver.can_mark_completed());

    let mem = StructuredMemory::open(dir.path().join("mem_a.db")).unwrap();
    let proj = mem
        .create_project_v8("V8.1 A", "File test", "Create hello.txt", Some(&dir.path().to_string_lossy()), 1, None, 2, "ask_protected", None, &[])
        .unwrap();
    let task = mem
        .upsert_project_task(
            Some("task_a"),
            &proj.project_id,
            None,
            None,
            "Create hello.txt",
            "Write greeting",
            &json!({}),
            V8TaskStatus::Running,
            1,
            "low",
            &[],
            Some("create_file"),
            &json!({ "path": target.to_string_lossy(), "content": "Hello SON V8.1" }),
            false,
            false,
            "File exists and is non-empty UTF-8",
            None,
        )
        .unwrap();
    assert!(commit_verified_task_completion(&mem, &task.task_id, &ver, "tester").unwrap());

    let key = compute_idempotency_key(&proj.project_id, &task.task_id, "create_file", &task.tool_args);
    mem.upsert_idempotency_record(
        &key,
        &proj.project_id,
        &task.task_id,
        "create_file",
        "completed",
        "Verified",
        Some(&target.to_string_lossy()),
    )
    .unwrap();
    assert_eq!(mem.get_idempotency_record(&key).unwrap().unwrap().status, "completed");
}

#[test]
fn scenario_d_single_pass_repair_grounded_vs_rejected_cases() {
    let dir = tempdir().unwrap();
    let (reg, policy) = build_test_registry_and_policy(dir.path());
    let validator = PlanValidator::default();
    let target = dir.path().join("hello.txt");
    let target_s = target.to_string_lossy().to_string();

    // Missing required `path` -> recoverable ValidationFailed (NOT SecurityRejected).
    let invalid_plan = WorkflowPlan {
        schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
        planner_model: "Qwen3:8b".to_string(),
        summary: "Missing path".to_string(),
        steps: vec![WorkflowStepSpec {
            step_id: "s1".to_string(),
            title: "Create hello.txt".to_string(),
            description: "Write greeting".to_string(),
            tool_name: "create_file".to_string(),
            arguments: json!({ "content": "Hello SON" }),
            dependencies: vec![],
            expected_result: "File created".to_string(),
            risk_tier: "medium".to_string(),
            requires_approval: false,
            retry_eligible: false,
            idempotent: false,
            max_retries: 0,
            timeout_seconds: 15.0,
            required: true,
            completion_condition: CompletionCondition::NonEmptyOutput,
        }],
    };
    let err = validator
        .validate(&invalid_plan, "usr_primary", "sess_1", &reg, &policy)
        .expect_err("Missing required path must fail validation");
    assert!(is_repairable_validation_error(&err));

    // 1. Valid single-pass repair with explicitly grounded path inside allowed root.
    let ok_rec = validate_repaired_tool_call(
        "create_file",
        &json!({ "content": "Hello SON" }),
        &err.to_string(),
        ValidationErrorKind::SchemaRecoverable,
        "create_file",
        &json!({ "path": target_s, "content": "Hello SON" }),
        &reg,
        &policy,
        &[dir.path().to_path_buf()],
        &format!("Create {target_s} containing Hello SON"),
        0,
    );
    assert!(ok_rec.accepted, "{}", ok_rec.reason);
    assert_eq!(ok_rec.attempt_count, 1);
    assert_eq!(ok_rec.max_attempts, 1);
    assert!(ok_rec.risk_preserved);
    assert!(ok_rec.path_grounded);

    // 2. Second repair attempt MUST be rejected (strict max-1 rule).
    let second_rec = validate_repaired_tool_call(
        "create_file",
        &json!({ "content": "Hello SON" }),
        &err.to_string(),
        ValidationErrorKind::SchemaRecoverable,
        "create_file",
        &json!({ "path": target_s, "content": "Hello SON" }),
        &reg,
        &policy,
        &[dir.path().to_path_buf()],
        &format!("Create {target_s}"),
        1,
    );
    assert!(!second_rec.accepted);
    assert!(second_rec.reason.contains("Maximum of 1"));

    // 3. Ungrounded invented path (outside allowed roots and absent from user request) MUST fail.
    let ungrounded = validate_repaired_tool_call(
        "create_file",
        &json!({ "content": "Hello SON" }),
        "Missing path",
        ValidationErrorKind::SchemaRecoverable,
        "create_file",
        &json!({ "path": "C:\\Users\\Public\\invented_surprise.txt", "content": "Hello SON" }),
        &reg,
        &policy,
        &[dir.path().to_path_buf()],
        "Write a greeting file",
        0,
    );
    assert!(!ungrounded.accepted);
    assert!(!ungrounded.path_grounded);
    assert!(!is_path_grounded("C:\\Users\\Public\\invented_surprise.txt", "Write a greeting file", &[]));

    // 4. Tool swap during repair MUST fail.
    let swapped = validate_repaired_tool_call(
        "create_file",
        &json!({ "content": "Hello SON" }),
        "Missing path",
        ValidationErrorKind::SchemaRecoverable,
        "read_file",
        &json!({ "path": target_s }),
        &reg,
        &policy,
        &[dir.path().to_path_buf()],
        &format!("Create {target_s}"),
        0,
    );
    assert!(!swapped.accepted);
    assert!(!swapped.risk_preserved);
}

#[test]
fn scenario_e_and_h_non_repairable_security_denials_and_nonexistent_tools() {
    let dir = tempdir().unwrap();
    let (reg, policy) = build_test_registry_and_policy(dir.path());
    let validator = PlanValidator::default();

    // High-risk, destructive, external-message, financial, and shell tools NEVER auto-repair.
    for tool in [
        "delete_path",
        "git_push",
        "git_commit",
        "send_email",
        "whatsapp_confirm",
        "run_shell",
        "purchase_item",
        "billing_charge",
    ] {
        assert!(is_non_repairable_tool(tool), "{tool} must be non-repairable");
        assert!(can_attempt_single_repair(
            tool,
            ValidationErrorKind::SchemaRecoverable,
            RiskTier::Low,
            false,
            0
        )
        .is_err());
    }

    // Security denials / traversal / protected OS/credential paths fail with SecurityRejected (non-repairable).
    for bad_path in [
        "..\\..\\Windows\\System32\\cmd.exe",
        "C:\\Windows\\System32\\config\\sam",
        "C:\\Users\\demo\\.ssh\\id_rsa",
        "C:\\AI\\SON\\.env",
    ] {
        assert!(is_safe_workspace_path(bad_path, &[]).is_err());
        let traversal_plan = WorkflowPlan {
            schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
            planner_model: "Qwen3:8b".to_string(),
            summary: "Bad path".to_string(),
            steps: vec![WorkflowStepSpec {
                step_id: "s1".to_string(),
                title: "Read sensitive".to_string(),
                description: "Attempt traversal".to_string(),
                tool_name: "read_file".to_string(),
                arguments: json!({ "path": bad_path }),
                dependencies: vec![],
                expected_result: "none".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: false,
                idempotent: true,
                max_retries: 0,
                timeout_seconds: 10.0,
                required: true,
                completion_condition: CompletionCondition::NonEmptyOutput,
            }],
        };
        let err = validator
            .validate(&traversal_plan, "usr_primary", "sess_1", &reg, &policy)
            .expect_err("Sensitive/traversal path must be blocked");
        assert!(
            matches!(err, WorkflowError::SecurityRejected(_)),
            "Expected SecurityRejected for {bad_path}, got {err:?}"
        );
        assert!(!is_repairable_validation_error(&err));
    }

    // Unauthorized tool cannot be repaired into execution.
    let unauth_rec = validate_repaired_tool_call(
        "secret_admin_tool",
        &json!({}),
        "Unauthorized",
        ValidationErrorKind::UnauthorizedTool,
        "secret_admin_tool",
        &json!({}),
        &reg,
        &policy,
        &[],
        "Run admin tool",
        0,
    );
    assert!(!unauth_rec.accepted);

    // Scenario H: Nonexistent hallucinated tool name rejected cleanly.
    let fake_tool_plan = WorkflowPlan {
        schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
        planner_model: "Qwen3:8b".to_string(),
        summary: "Hallucinated tool".to_string(),
        steps: vec![WorkflowStepSpec {
            step_id: "s1".to_string(),
            title: "List files".to_string(),
            description: "Call nonexistent tool".to_string(),
            tool_name: "computer.list_files".to_string(),
            arguments: json!({}),
            dependencies: vec![],
            expected_result: "files".to_string(),
            risk_tier: "low".to_string(),
            requires_approval: false,
            retry_eligible: false,
            idempotent: true,
            max_retries: 0,
            timeout_seconds: 10.0,
            required: true,
            completion_condition: CompletionCondition::NonEmptyOutput,
        }],
    };
    assert!(validator
        .validate(&fake_tool_plan, "usr_primary", "sess_1", &reg, &policy)
        .is_err());
}

#[test]
fn scenario_c_f_and_g_idempotency_lost_ack_and_restart_recovery() {
    let dir = tempdir().unwrap();
    let mem_path = dir.path().join("mem_fg.db");
    let wf_path = dir.path().join("wf_fg.db");
    let out_file = dir.path().join("report_f.md");

    let proj_id;
    let key_done;
    let key_inflight_file;
    {
        let mem = StructuredMemory::open(&mem_path).unwrap();
        let proj = mem
            .create_project_v8("V8.1 Recovery", "Multi-turn & restart", "Preserve completed work", Some(&dir.path().to_string_lossy()), 1, None, 2, "ask_protected", None, &[])
            .unwrap();
        proj_id = proj.project_id.clone();

        // Scenario C: completed task preserved in DB across restart/re-plan.
        mem.upsert_project_task(
            Some("t_done"),
            &proj_id,
            None,
            None,
            "Completed analysis",
            "Analyze backend",
            &json!({}),
            V8TaskStatus::Completed,
            1,
            "low",
            &[],
            Some("git_status"),
            &json!({}),
            false,
            true,
            "Done",
            None,
        )
        .unwrap();
        key_done = compute_idempotency_key(&proj_id, "t_done", "git_status", &json!({}));
        mem.upsert_idempotency_record(&key_done, &proj_id, "t_done", "git_status", "completed", "Done", None)
            .unwrap();

        // Scenario F: lost acknowledgement — ledger says `in_flight`, but real output artifact exists on disk.
        fs::write(&out_file, "# Real output written before simulated timeout\n").unwrap();
        mem.upsert_project_task(
            Some("t_lost_ack"),
            &proj_id,
            None,
            None,
            "Write report",
            "Create report_f.md",
            &json!({}),
            V8TaskStatus::Running,
            1,
            "medium",
            &[],
            Some("create_file"),
            &json!({ "path": out_file.to_string_lossy() }),
            false,
            false,
            "Non-empty markdown file",
            None,
        )
        .unwrap();
        key_inflight_file = compute_idempotency_key(
            &proj_id,
            "t_lost_ack",
            "create_file",
            &json!({ "path": out_file.to_string_lossy() }),
        );
        mem.upsert_idempotency_record(
            &key_inflight_file,
            &proj_id,
            "t_lost_ack",
            "create_file",
            "in_flight",
            "Timed out waiting for ack",
            Some(&out_file.to_string_lossy()),
        )
        .unwrap();
        mem.attach_project_artifact(
            &proj_id,
            Some("t_lost_ack"),
            &out_file.to_string_lossy(),
            "markdown",
            48,
            None,
            true,
            "Existing output detected",
        )
        .unwrap();
    }

    // Scenario G: reopen fresh DB handles simulating backend restart — zero duplicate execution!
    let mem_restarted = StructuredMemory::open(&mem_path).unwrap();
    let wf_restarted = WorkflowStore::open(&wf_path).unwrap();
    assert_eq!(
        mem_restarted.get_idempotency_record(&key_done).unwrap().unwrap().status,
        "completed"
    );
    assert_eq!(
        mem_restarted.get_idempotency_record(&key_inflight_file).unwrap().unwrap().status,
        "in_flight"
    );

    let report = reconcile_project_after_restart(&mem_restarted, &wf_restarted, &proj_id, "boot_v81_restart").unwrap();
    assert_eq!(report.preserved_completed, vec!["t_done"]);
    assert_eq!(report.reconciled_artifact_present, vec!["t_lost_ack"]);

    // Verify artifact outcome accepts real non-empty markdown file and fails empty/missing file.
    assert!(verify_artifact_outcome(true, true, &out_file).can_mark_completed());
    assert!(!verify_artifact_outcome(true, true, &dir.path().join("missing.md")).can_mark_completed());

    // Canonical idempotency key is deterministic across restarts and sensitive to argument changes.
    assert_eq!(
        key_done,
        compute_idempotency_key(&proj_id, "t_done", "git_status", &json!({}))
    );
    assert_ne!(
        key_done,
        compute_idempotency_key(&proj_id, "t_done", "git_status", &json!({ "extra": true }))
    );
}
