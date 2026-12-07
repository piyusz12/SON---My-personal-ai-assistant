//! Phase 12 Polyglot Workflow & IPC Integration Tests (Scenarios 33-41).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::json;
use son_config::SonConfig;
use son_core::{HostAgent, IpcMessageEnvelope, SonOrchestrator};
use son_ipc::ProtocolDispatcher;
use son_runtime::{ComponentHealthState, RuntimeSupervisor};
use son_tools::{ToolCategory, ToolDefinition, ToolParameterSpec};
use son_workflow::{
    CompletionCondition, WorkflowPlan, WorkflowState, WorkflowStepSpec, CURRENT_PLAN_SCHEMA_VERSION,
};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;

fn make_orchestrator(
    dir: &TempDir,
    enable_python: bool,
) -> (Arc<SonConfig>, RuntimeSupervisor, Arc<SonOrchestrator>) {
    let mut cfg = SonConfig::load_from_root(dir.path()).expect("cfg");
    cfg.paths = son_config::PathsConfig::from_root(dir.path());
    cfg.paths.python_dir = PathBuf::from(r"C:\AI\SON\python");
    cfg.paths.ensure_directories().expect("dirs");
    cfg.python.enabled = enable_python;
    let cfg = Arc::new(cfg);

    let sup = RuntimeSupervisor::new((*cfg).clone()).expect("supervisor");
    let orch = SonOrchestrator::bootstrap_with_runtime(
        Arc::clone(&sup.config),
        Arc::clone(&sup.event_bus),
        Arc::clone(&sup.health),
        Arc::clone(&sup.diagnostics),
        Arc::clone(&sup.circuit_breakers),
        Arc::clone(&sup.registry),
    )
    .expect("bootstrap");
    (cfg, sup, orch)
}

#[tokio::test]
async fn scenarios_33_to_41_python_tools_workflows_approvals_ipc_and_recovery() {
    let dir = TempDir::new().expect("temp dir");
    let (cfg, _sup, orch) = make_orchestrator(&dir, true);

    // Scenario 33: Registered py.* tools appear in DefensiveToolRegistry and are allowed by PolicyEngine.
    let extract_def = orch
        .registry
        .get_definition("py.document_worker.extract_text");
    assert!(
        extract_def.is_some(),
        "py.document_worker.extract_text must be registered"
    );
    assert!(orch
        .policy
        .is_tool_authorized("py.document_worker.extract_text"));
    assert!(orch
        .registry
        .get_definition("py.ai_ml_worker.rerank_documents")
        .is_some());

    // Prepare real synthetic workspace data file inside allowed data_dir.
    let doc_path = cfg.paths.data_dir.join("polyglot_note.txt");
    fs::write(
        &doc_path,
        "SON V4.7 executes Rust core orchestration and Python AI/ML workers safely.",
    )
    .unwrap();

    // Scenarios 34, 35, 37: Submit multi-step WorkflowPlan mixing Python Document Worker + AI/ML Worker.
    let wf = orch
        .workflow
        .create_workflow(
            "Extract polyglot note and rerank snippets",
            "usr_primary",
            "sess_v47",
        )
        .expect("create workflow");

    let plan = WorkflowPlan {
        schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
        planner_model: "deterministic_test".to_string(),
        summary: "Extract document text and rerank candidate insights".to_string(),
        steps: vec![
            WorkflowStepSpec {
                step_id: "extract_doc".to_string(),
                title: "Extract document text".to_string(),
                description: "Read note via python document_worker".to_string(),
                tool_name: "py.document_worker.extract_text".to_string(),
                arguments: json!({ "path": doc_path }),
                dependencies: Vec::new(),
                expected_result: "Extracted document content".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: true,
                max_retries: 1,
                idempotent: true,
                timeout_seconds: 15.0,
                required: true,
                completion_condition: CompletionCondition::JsonFieldEquals {
                    pointer: "/format".to_string(),
                    expected: json!("txt"),
                },
            },
            WorkflowStepSpec {
                step_id: "rerank_hits".to_string(),
                title: "Rerank snippets".to_string(),
                description: "Rank extracted content against query".to_string(),
                tool_name: "py.ai_ml_worker.rerank_documents".to_string(),
                arguments: json!({
                    "query": "Rust core orchestration",
                    "documents": [
                        { "id": "a", "text": "Unrelated topic" },
                        { "id": "b", "text": "{{extract_doc.text}}" }
                    ],
                    "top_k": 2
                }),
                dependencies: vec!["extract_doc".to_string()],
                expected_result: "Ranked matches".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: true,
                max_retries: 1,
                idempotent: true,
                timeout_seconds: 15.0,
                required: true,
                completion_condition: CompletionCondition::NonEmptyOutput,
            },
        ],
    };

    let submitted = orch
        .workflow
        .plan_workflow(&wf.workflow_id, Some(plan), None, "usr_primary", false)
        .await
        .expect("submit plan");
    assert_eq!(submitted.workflow.state, WorkflowState::Ready);

    let done = orch
        .workflow
        .execute_workflow_blocking(&wf.workflow_id)
        .await
        .expect("execute workflow");
    assert_eq!(done.workflow.state, WorkflowState::Completed);
    let step2_out = done.steps[1].output.as_ref().expect("step2 output");
    assert_eq!(step2_out["ranked"][0]["id"], json!("b"));

    // Scenario 36 & 40: Register a high-risk mutating step requiring explicit PolicyEngine approval
    // and mark it non-idempotent so interruption prevents silent duplicate execution.
    let mut high_params = HashMap::new();
    high_params.insert(
        "text".to_string(),
        ToolParameterSpec {
            param_type: "string".to_string(),
            description: "input".to_string(),
            default: None,
            enum_values: None,
            items: None,
        },
    );
    orch.policy.allow_tool("py.mutating_probe.run");
    let count_file = cfg.paths.data_dir.join("mut_count.txt");
    let cf_clone = count_file.clone();
    orch.registry.register(
        ToolDefinition {
            name: "py.mutating_probe.run".to_string(),
            description: "High risk python step simulation".to_string(),
            category: ToolCategory::General,
            execution_tier: "python_worker".to_string(),
            risk_tier: son_security::policy::RiskTier::High,
            timeout_seconds: 10.0,
            requires_approval: true,
            parameters: high_params,
            required: vec!["text".to_string()],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        Some(Arc::new(move |_| {
            let p = cf_clone.clone();
            Box::pin(async move {
                let n = fs::read_to_string(&p)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .unwrap_or(0)
                    + 1;
                fs::write(&p, n.to_string()).unwrap();
                Ok(json!({ "runs": n }))
            })
        })),
    );

    let wf_high = orch
        .workflow
        .create_workflow("Run high-risk Python action", "usr_primary", "sess_v47")
        .expect("create high wf");
    let high_plan = WorkflowPlan {
        schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
        planner_model: "deterministic_test".to_string(),
        summary: "Gated step".to_string(),
        steps: vec![WorkflowStepSpec {
            step_id: "mut_step".to_string(),
            title: "Mutating step".to_string(),
            description: "Requires approval".to_string(),
            tool_name: "py.mutating_probe.run".to_string(),
            arguments: json!({ "text": "approve me" }),
            dependencies: Vec::new(),
            expected_result: "Runs once after approval".to_string(),
            risk_tier: "high".to_string(),
            requires_approval: true,
            retry_eligible: false,
            max_retries: 0,
            idempotent: false,
            timeout_seconds: 10.0,
            required: true,
            completion_condition: CompletionCondition::NonEmptyOutput,
        }],
    };
    let awaiting = orch
        .workflow
        .plan_workflow(
            &wf_high.workflow_id,
            Some(high_plan),
            None,
            "usr_primary",
            false,
        )
        .await
        .expect("submit high plan");
    assert_eq!(awaiting.workflow.state, WorkflowState::AwaitingApproval);
    assert!(
        !count_file.exists(),
        "High-risk step must not execute before approval"
    );

    let approval_id = awaiting.approvals[0].approval_id.clone();
    orch.workflow
        .approve_step(&wf_high.workflow_id, &approval_id, "Dad", None)
        .expect("approve step");
    let done_high = orch
        .workflow
        .execute_workflow_blocking(&wf_high.workflow_id)
        .await
        .expect("exec approved");
    assert_eq!(done_high.workflow.state, WorkflowState::Completed);
    assert_eq!(fs::read_to_string(&count_file).unwrap().trim(), "1");

    // Scenario 41: IPC python.* dispatch + audit trail + graceful shutdown cleanup
    let host_agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let dispatcher = ProtocolDispatcher::new(host_agent);

    let env_for = |action: &str, payload: serde_json::Value| IpcMessageEnvelope {
        protocol_version: "1.0".to_string(),
        message_id: format!("m_{action}"),
        request_id: format!("r_{action}"),
        message_type: "REQUEST".to_string(),
        action: action.to_string(),
        timestamp: 0.0,
        payload: Some(payload),
        error: None,
    };

    let st_resp = dispatcher
        .dispatch_envelope(env_for("python.status", json!({})))
        .await;
    assert_eq!(st_resp.payload["status"], json!("SUCCESS"));
    assert_eq!(
        st_resp.payload["snapshot"]["runtime"]["available"],
        json!(true)
    );

    let start_resp = dispatcher
        .dispatch_envelope(env_for(
            "python.worker.start",
            json!({ "worker_id": "document_worker" }),
        ))
        .await;
    assert_eq!(start_resp.payload["status"], json!("SUCCESS"));

    let disable_resp = dispatcher
        .dispatch_envelope(env_for(
            "python.worker.disable",
            json!({ "worker_id": "document_worker" }),
        ))
        .await;
    assert_eq!(disable_resp.payload["status"], json!("SUCCESS"));
    assert!(
        !orch
            .registry
            .get_definition("py.document_worker.extract_text")
            .unwrap()
            .enabled
    );

    let enable_resp = dispatcher
        .dispatch_envelope(env_for(
            "python.worker.enable",
            json!({ "worker_id": "document_worker" }),
        ))
        .await;
    assert_eq!(enable_resp.payload["status"], json!("SUCCESS"));
    assert!(
        orch.registry
            .get_definition("py.document_worker.extract_text")
            .unwrap()
            .enabled
    );

    orch.python_runtime.shutdown_all().await;

    let audit_raw =
        fs::read_to_string(cfg.paths.logs_dir.join("security_audit.jsonl")).unwrap_or_default();
    assert!(audit_raw.contains("PYTHON_WORKER_EXECUTION"));
    assert!(audit_raw.contains("PYTHON_WORKER_STARTED"));
}

#[tokio::test]
async fn base_mode_operates_cleanly_with_python_disabled() {
    let dir = TempDir::new().expect("temp dir");
    let (_cfg, _sup, orch) = make_orchestrator(&dir, false);
    let snap = orch.refresh_all_health_probes().await;
    assert_eq!(
        snap.components["python_runtime"].state,
        ComponentHealthState::Disabled
    );
    // Core Rust tools stay active without Python
    assert!(
        orch.registry
            .get_definition("get_system_info")
            .unwrap()
            .enabled
    );
    assert!(
        !orch
            .registry
            .get_definition("py.document_worker.extract_text")
            .unwrap()
            .enabled
    );
}
