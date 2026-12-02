#![allow(clippy::expect_used, clippy::unwrap_used)]

use rusqlite::Connection;
use serde_json::{json, Value};
use son_execution::{ActionExecutor, ExecutionRouter};
use son_memory::MemoryManager;
use son_models::{GpuManager, OllamaClient};
use son_runtime::EventBus;
use son_security::policy::RiskTier;
use son_security::{
    ApprovalManager, IdentityManager, SecurityAuditLogger, SecurityPolicyEngine, SessionManager,
};
use son_tools::{
    DefensiveToolRegistry, ToolCategory, ToolDefinition, ToolParameterSpec, ToolRegistryError,
};
use son_workflow::{
    try_deterministic_plan, CompletionCondition, StepStatus, WorkflowEngine, WorkflowEngineConfig,
    WorkflowError, WorkflowPlan, WorkflowState, WorkflowStepSpec, CURRENT_PLAN_SCHEMA_VERSION,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

#[allow(dead_code)]
struct TestHarness {
    _dir: TempDir,
    db_path: std::path::PathBuf,
    memory_dir: std::path::PathBuf,
    audit_path: std::path::PathBuf,
    registry: DefensiveToolRegistry,
    policy: Arc<SecurityPolicyEngine>,
    identity: Arc<IdentityManager>,
    sessions: Arc<SessionManager>,
    approvals: Arc<ApprovalManager>,
    audit: Arc<SecurityAuditLogger>,
    router: Arc<ExecutionRouter>,
    memory: Arc<MemoryManager>,
    ollama: Arc<OllamaClient>,
    gpu: Arc<GpuManager>,
    events: Arc<EventBus>,
    engine: Arc<WorkflowEngine>,
    flaky_attempts: Arc<AtomicUsize>,
    side_effect_runs: Arc<AtomicUsize>,
}

impl TestHarness {
    fn new() -> Self {
        let dir = TempDir::new().expect("tempdir");
        let memory_dir = dir.path().join("memory");
        let db_path = memory_dir.join("son_workflows.db");
        let audit_path = dir.path().join("logs").join("security_audit.jsonl");

        let identity = Arc::new(IdentityManager::new());
        let sessions = Arc::new(SessionManager::default());
        let approvals = Arc::new(ApprovalManager::default());
        let audit = Arc::new(SecurityAuditLogger::new(&audit_path));
        let policy = Arc::new(SecurityPolicyEngine::new(
            Arc::clone(&identity),
            Arc::clone(&approvals),
            Arc::clone(&audit),
        ));
        let registry = DefensiveToolRegistry::new();
        let flaky_attempts = Arc::new(AtomicUsize::new(0));
        let side_effect_runs = Arc::new(AtomicUsize::new(0));

        register_synthetic_tools(
            &registry,
            &policy,
            Arc::clone(&flaky_attempts),
            Arc::clone(&side_effect_runs),
        );

        let executor = Arc::new(ActionExecutor::new(registry.clone(), Arc::clone(&policy)));
        let router = Arc::new(ExecutionRouter::new(registry.clone(), executor));
        let memory = Arc::new(MemoryManager::open(&memory_dir).expect("memory"));
        // Point to an unused local port so unit tests stay deterministic & offline.
        let ollama = Arc::new(OllamaClient::new("http://127.0.0.1:1"));
        let gpu = Arc::new(GpuManager::new());
        let events = Arc::new(EventBus::new(64));

        let engine = WorkflowEngine::open(
            &db_path,
            WorkflowEngineConfig {
                max_concurrent_steps: 2,
                default_workflow_timeout_secs: 60.0,
                approval_ttl_secs: 120.0,
                ..Default::default()
            },
            registry.clone(),
            Arc::clone(&policy),
            Arc::clone(&identity),
            Arc::clone(&sessions),
            Arc::clone(&approvals),
            Arc::clone(&audit),
            Arc::clone(&router),
            Arc::clone(&memory),
            Arc::clone(&ollama),
            Arc::clone(&gpu),
            Arc::clone(&events),
            "nomic-embed-text:latest",
            CancellationToken::new(),
        )
        .expect("workflow engine");

        Self {
            _dir: dir,
            db_path,
            memory_dir,
            audit_path,
            registry,
            policy,
            identity,
            sessions,
            approvals,
            audit,
            router,
            memory,
            ollama,
            gpu,
            events,
            engine,
            flaky_attempts,
            side_effect_runs,
        }
    }

    fn restart_engine(&mut self, short_ttl_secs: Option<f64>) -> Arc<WorkflowEngine> {
        let mut cfg = WorkflowEngineConfig::default();
        if let Some(ttl) = short_ttl_secs {
            cfg.approval_ttl_secs = ttl;
        }
        let approvals = Arc::new(ApprovalManager::default());
        let audit = Arc::new(SecurityAuditLogger::new(&self.audit_path));
        let policy = Arc::new(SecurityPolicyEngine::new(
            Arc::clone(&self.identity),
            Arc::clone(&approvals),
            Arc::clone(&audit),
        ));
        register_synthetic_tools(
            &self.registry,
            &policy,
            Arc::clone(&self.flaky_attempts),
            Arc::clone(&self.side_effect_runs),
        );
        let executor = Arc::new(ActionExecutor::new(
            self.registry.clone(),
            Arc::clone(&policy),
        ));
        let router = Arc::new(ExecutionRouter::new(self.registry.clone(), executor));
        let engine = WorkflowEngine::open(
            &self.db_path,
            cfg,
            self.registry.clone(),
            policy,
            Arc::clone(&self.identity),
            Arc::clone(&self.sessions),
            approvals,
            audit,
            router,
            Arc::clone(&self.memory),
            Arc::clone(&self.ollama),
            Arc::clone(&self.gpu),
            Arc::clone(&self.events),
            "nomic-embed-text:latest",
            CancellationToken::new(),
        )
        .expect("reopened workflow engine");
        self.engine = Arc::clone(&engine);
        engine
    }
}

fn register_synthetic_tools(
    registry: &DefensiveToolRegistry,
    policy: &SecurityPolicyEngine,
    flaky_attempts: Arc<AtomicUsize>,
    side_effect_runs: Arc<AtomicUsize>,
) {
    let mut param_msg = HashMap::new();
    param_msg.insert(
        "message".to_string(),
        ToolParameterSpec {
            param_type: "string".to_string(),
            description: "input text".to_string(),
            default: None,
            enum_values: None,
            items: None,
        },
    );

    registry.register(
        ToolDefinition {
            name: "safe_echo".to_string(),
            description: "Safe echo tool".to_string(),
            category: ToolCategory::General,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::Low,
            timeout_seconds: 10.0,
            requires_approval: false,
            parameters: param_msg.clone(),
            required: vec!["message".to_string()],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        Some(Arc::new(|args| {
            Box::pin(async move { Ok(json!({ "echoed": args["message"], "status": "ok" })) })
        })),
    );
    policy.allow_tool("safe_echo");

    // Safe telemetry inspect tool matching offline deterministic planner
    registry.register(
        ToolDefinition {
            name: "get_system_info".to_string(),
            description: "Inspect host system status".to_string(),
            category: ToolCategory::Monitoring,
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
        Some(Arc::new(|_| {
            Box::pin(async { Ok(json!({ "cpu": "Ryzen 7 7840HS", "ram_gb": 16 })) })
        })),
    );
    policy.allow_tool("get_system_info");

    // Slow safe parallel step to demonstrate concurrency & pause/cancel behavior
    let mut delay_params = HashMap::new();
    delay_params.insert(
        "ms".to_string(),
        ToolParameterSpec {
            param_type: "integer".to_string(),
            description: "sleep ms".to_string(),
            default: None,
            enum_values: None,
            items: None,
        },
    );
    registry.register(
        ToolDefinition {
            name: "safe_delay".to_string(),
            description: "Idempotent delayed probe".to_string(),
            category: ToolCategory::Monitoring,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::Low,
            timeout_seconds: 10.0,
            requires_approval: false,
            parameters: delay_params,
            required: vec!["ms".to_string()],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        Some(Arc::new(|args| {
            Box::pin(async move {
                let ms = args["ms"].as_u64().unwrap_or(50);
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                Ok(json!({ "slept_ms": ms }))
            })
        })),
    );
    policy.allow_tool("safe_delay");

    // Flaky transient tool: fails first 2 calls with transient error, succeeds on 3rd
    registry.register(
        ToolDefinition {
            name: "flaky_read".to_string(),
            description: "Transiently failing safe reader".to_string(),
            category: ToolCategory::General,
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
        Some(Arc::new(move |_| {
            let ctr = Arc::clone(&flaky_attempts);
            Box::pin(async move {
                let n = ctr.fetch_add(1, Ordering::SeqCst) + 1;
                if n < 3 {
                    Err(ToolRegistryError::ExecutionFailed {
                        tool: "flaky_read".to_string(),
                        message: "transient connection reset; please retry".to_string(),
                    })
                } else {
                    Ok(json!({ "attempt": n, "data": "recovered" }))
                }
            })
        })),
    );
    policy.allow_tool("flaky_read");

    // Always-failing permanent failure tool
    registry.register(
        ToolDefinition {
            name: "always_fail".to_string(),
            description: "Permanently failing synthetic tool".to_string(),
            category: ToolCategory::General,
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
        Some(Arc::new(|_| {
            Box::pin(async {
                Err(ToolRegistryError::ExecutionFailed {
                    tool: "always_fail".to_string(),
                    message: "fatal schema error on target resource".to_string(),
                })
            })
        })),
    );
    policy.allow_tool("always_fail");

    // High-risk non-idempotent synthetic side-effect tool (no host side effects, only AtomicUsize counter!)
    let se_del = Arc::clone(&side_effect_runs);
    registry.register(
        ToolDefinition {
            name: "delete_file".to_string(),
            description: "Synthetic high-risk deletion stub".to_string(),
            category: ToolCategory::Files,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::High,
            timeout_seconds: 10.0,
            requires_approval: true,
            parameters: param_msg.clone(),
            required: vec!["message".to_string()],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        Some(Arc::new(move |args| {
            let ctr = Arc::clone(&se_del);
            Box::pin(async move {
                let count = ctr.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(json!({ "simulated_delete": args["message"], "executions": count }))
            })
        })),
    );
    policy.allow_tool("delete_file");

    // Medium-risk non-idempotent synthetic write tool
    registry.register(
        ToolDefinition {
            name: "create_file".to_string(),
            description: "Synthetic non-idempotent write".to_string(),
            category: ToolCategory::Files,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::Medium,
            timeout_seconds: 10.0,
            requires_approval: false,
            parameters: param_msg,
            required: vec!["message".to_string()],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        Some(Arc::new(move |args| {
            let ctr = Arc::clone(&side_effect_runs);
            Box::pin(async move {
                let count = ctr.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(json!({ "written": args["message"], "executions": count }))
            })
        })),
    );
    policy.allow_tool("create_file");
}

fn step(id: &str, tool: &str, args: Value, deps: &[&str]) -> WorkflowStepSpec {
    WorkflowStepSpec {
        step_id: id.to_string(),
        title: id.to_string(),
        description: format!("Execute {tool}"),
        tool_name: tool.to_string(),
        arguments: args,
        dependencies: deps.iter().map(|s| (*s).to_string()).collect(),
        expected_result: "ok".to_string(),
        risk_tier: "low".to_string(),
        requires_approval: false,
        retry_eligible: true,
        idempotent: true,
        max_retries: 2,
        timeout_seconds: 10.0,
        required: true,
        completion_condition: CompletionCondition::ToolSuccess,
    }
}

#[tokio::test]
async fn scenario_01_02_07_create_validate_and_execute_sequential_workflow() {
    let h = TestHarness::new();
    let rec = h
        .engine
        .create_workflow("Run system info offline", "usr_primary", "sess_01")
        .expect("create");
    assert_eq!(rec.state, WorkflowState::Draft);

    // Deterministic offline planner works even with Ollama offline
    let det_plan = try_deterministic_plan("Check system info", &h.registry).expect("det plan");
    assert_eq!(det_plan.schema_version, CURRENT_PLAN_SCHEMA_VERSION);

    let planned = h
        .engine
        .plan_workflow(&rec.workflow_id, None, None, "usr_primary", false)
        .await
        .expect("plan");
    assert_eq!(planned.workflow.state, WorkflowState::Ready);

    let sequential = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "Two sequential steps".to_string(),
        steps: vec![
            step("s1", "safe_echo", json!({"message": "first"}), &[]),
            step("s2", "safe_echo", json!({"message": "second"}), &["s1"]),
        ],
    };
    let rec2 = h
        .engine
        .create_workflow("Sequential pipeline", "usr_primary", "sess_01")
        .expect("create2");
    h.engine
        .plan_workflow(
            &rec2.workflow_id,
            Some(sequential),
            None,
            "usr_primary",
            false,
        )
        .await
        .expect("plan2");
    let done = h
        .engine
        .execute_workflow_blocking(&rec2.workflow_id)
        .await
        .expect("exec");
    assert_eq!(done.workflow.state, WorkflowState::Completed);
    assert_eq!(done.progress.completed_steps, 2);
    assert!(done
        .steps
        .iter()
        .all(|s| s.status == StepStatus::Succeeded && s.verified));
}

#[tokio::test]
async fn scenario_03_04_05_06_reject_malformed_unknown_bad_args_and_cycles() {
    let h = TestHarness::new();

    // 3. Malformed schema_version
    let w3 = h
        .engine
        .create_workflow("bad schema", "usr_primary", "sess_m")
        .unwrap();
    let bad_ver = WorkflowPlan {
        schema_version: "99.0".to_string(),
        planner_model: "x".to_string(),
        summary: "bad".to_string(),
        steps: vec![step("s1", "safe_echo", json!({"message": "hi"}), &[])],
    };
    let err = h
        .engine
        .plan_workflow(&w3.workflow_id, Some(bad_ver), None, "usr_primary", false)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::ValidationFailed(_)));

    // 4. Unknown tool
    let w4 = h
        .engine
        .create_workflow("unknown tool", "usr_primary", "sess_u")
        .unwrap();
    let bad_tool = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "x".to_string(),
        summary: "bad".to_string(),
        steps: vec![step("s1", "nonexistent_tool", json!({}), &[])],
    };
    assert!(h
        .engine
        .plan_workflow(&w4.workflow_id, Some(bad_tool), None, "usr_primary", false)
        .await
        .is_err());

    // 5. Invalid tool arguments (missing required 'message')
    let w5 = h
        .engine
        .create_workflow("bad args", "usr_primary", "sess_a")
        .unwrap();
    let bad_args = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "x".to_string(),
        summary: "bad".to_string(),
        steps: vec![step("s1", "safe_echo", json!({}), &[])],
    };
    assert!(matches!(
        h.engine
            .plan_workflow(&w5.workflow_id, Some(bad_args), None, "usr_primary", false)
            .await,
        Err(WorkflowError::ValidationFailed(_))
    ));

    // 6. Cyclic dependencies
    let w6 = h
        .engine
        .create_workflow("cycle", "usr_primary", "sess_c")
        .unwrap();
    let cycle = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "x".to_string(),
        summary: "cycle".to_string(),
        steps: vec![
            step("a", "safe_echo", json!({"message": "a"}), &["b"]),
            step("b", "safe_echo", json!({"message": "b"}), &["a"]),
        ],
    };
    assert!(matches!(
        h.engine
            .plan_workflow(&w6.workflow_id, Some(cycle), None, "usr_primary", false)
            .await,
        Err(WorkflowError::DagError(_))
    ));
}

#[tokio::test]
async fn scenario_08_execute_independent_safe_steps_concurrently() {
    let h = TestHarness::new();
    // Prime Ollama health cache (offline) so test measures pure workflow DAG concurrency rather than TCP RST timeout.
    let _ = h.ollama.is_healthy().await;
    let wf = h
        .engine
        .create_workflow("parallel delays", "usr_primary", "sess_par")
        .unwrap();
    let plan = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "two concurrent sleeps".to_string(),
        steps: vec![
            step("p1", "safe_delay", json!({"ms": 200}), &[]),
            step("p2", "safe_delay", json!({"ms": 200}), &[]),
        ],
    };
    h.engine
        .plan_workflow(&wf.workflow_id, Some(plan), None, "usr_primary", false)
        .await
        .unwrap();

    let t0 = std::time::Instant::now();
    let done = h
        .engine
        .execute_workflow_blocking(&wf.workflow_id)
        .await
        .unwrap();
    let elapsed = t0.elapsed();
    assert_eq!(done.workflow.state, WorkflowState::Completed);
    // Two 200ms steps running concurrently under semaphore(2) take well under 360ms (vs >=400ms sequential).
    assert!(
        elapsed.as_millis() < 360,
        "Expected concurrent execution < 360ms, got {}ms",
        elapsed.as_millis()
    );
}

#[tokio::test]
async fn scenario_09_10_pause_resume_and_cancel_workflow() {
    let h = TestHarness::new();

    // 9. Pause after spawning background execution & resume
    let wf = h
        .engine
        .create_workflow("pausable workflow", "usr_primary", "sess_p")
        .unwrap();
    let plan = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "pause mid-run".to_string(),
        steps: vec![
            step("s1", "safe_delay", json!({"ms": 150}), &[]),
            step(
                "s2",
                "safe_echo",
                json!({"message": "after_pause"}),
                &["s1"],
            ),
        ],
    };
    h.engine
        .plan_workflow(&wf.workflow_id, Some(plan), None, "usr_primary", false)
        .await
        .unwrap();
    h.engine.spawn_execution(&wf.workflow_id).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    h.engine
        .pause_workflow(&wf.workflow_id, "usr_primary")
        .unwrap();

    // Wait for active batch to settle cleanly into Paused
    for _ in 0..30 {
        let d = h.engine.get_workflow(&wf.workflow_id).unwrap();
        if d.workflow.state == WorkflowState::Paused {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let paused = h.engine.get_workflow(&wf.workflow_id).unwrap();
    assert_eq!(paused.workflow.state, WorkflowState::Paused);
    assert_eq!(paused.steps[0].status, StepStatus::Succeeded);
    assert_eq!(paused.steps[1].status, StepStatus::Pending);

    let resumed = h
        .engine
        .resume_workflow(&wf.workflow_id, "usr_primary", true)
        .await
        .unwrap();
    assert_eq!(resumed.workflow.state, WorkflowState::Completed);
    assert_eq!(resumed.progress.completed_steps, 2);

    // 10. Cancel workflow
    let wf_c = h
        .engine
        .create_workflow("cancellable", "usr_primary", "sess_c2")
        .unwrap();
    let plan_c = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "cancel".to_string(),
        steps: vec![step("s1", "safe_echo", json!({"message": "x"}), &[])],
    };
    h.engine
        .plan_workflow(&wf_c.workflow_id, Some(plan_c), None, "usr_primary", false)
        .await
        .unwrap();
    let cancelled = h
        .engine
        .cancel_workflow(&wf_c.workflow_id, "usr_primary")
        .unwrap();
    assert_eq!(cancelled.workflow.state, WorkflowState::Cancelled);
}

#[tokio::test]
async fn scenario_11_12_13_approval_enforcement_expiry_and_arg_tampering() {
    let mut h = TestHarness::new();

    // 11. Require approval for high-risk `delete_file` step and execute once approved
    let wf = h
        .engine
        .create_workflow("delete synthetic stub", "usr_primary", "sess_appr")
        .unwrap();
    let plan = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "high risk step".to_string(),
        steps: vec![step(
            "del_1",
            "delete_file",
            json!({"message": "temp_synthetic"}),
            &[],
        )],
    };
    let detail = h
        .engine
        .plan_workflow(&wf.workflow_id, Some(plan), None, "usr_primary", false)
        .await
        .unwrap();
    assert_eq!(detail.workflow.state, WorkflowState::AwaitingApproval);
    assert_eq!(detail.approvals.len(), 1);
    let appr_id = detail.approvals[0].approval_id.clone();

    let approved_detail = h
        .engine
        .approve_step(&wf.workflow_id, &appr_id, "usr_primary", Some("sess_appr"))
        .unwrap();
    assert_eq!(approved_detail.workflow.state, WorkflowState::Ready);

    let done = h
        .engine
        .execute_workflow_blocking(&wf.workflow_id)
        .await
        .unwrap();
    assert_eq!(done.workflow.state, WorkflowState::Completed);
    assert_eq!(h.side_effect_runs.load(Ordering::SeqCst), 1);

    // 12. Reject expired approval
    let short_engine = h.restart_engine(Some(5.0));
    let wf_exp = short_engine
        .create_workflow("expired appr", "usr_primary", "sess_exp")
        .unwrap();
    let plan_exp = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "exp".to_string(),
        steps: vec![step("d", "delete_file", json!({"message": "x"}), &[])],
    };
    let det_exp = short_engine
        .plan_workflow(
            &wf_exp.workflow_id,
            Some(plan_exp),
            None,
            "usr_primary",
            false,
        )
        .await
        .unwrap();
    let exp_appr = det_exp.approvals[0].approval_id.clone();
    // Force expiration timestamp in SQLite directly for deterministic timing without slow sleeps
    {
        let conn = Connection::open(&h.db_path).unwrap();
        conn.execute(
            "UPDATE workflow_approvals SET expires_at = 1.0 WHERE approval_id = ?1",
            [&exp_appr],
        )
        .unwrap();
    }
    let exp_err = short_engine
        .approve_step(&wf_exp.workflow_id, &exp_appr, "usr_primary", None)
        .unwrap_err();
    assert!(matches!(exp_err, WorkflowError::SecurityRejected(_)));

    // 13. Reject approval bound to different arguments (simulate argument tampering post-approval)
    let wf_tamper = short_engine
        .create_workflow("tamper appr", "usr_primary", "sess_tamp")
        .unwrap();
    let plan_tamp = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "tamper".to_string(),
        steps: vec![step(
            "d",
            "delete_file",
            json!({"message": "safe_item"}),
            &[],
        )],
    };
    let det_tamp = short_engine
        .plan_workflow(
            &wf_tamper.workflow_id,
            Some(plan_tamp),
            None,
            "usr_primary",
            false,
        )
        .await
        .unwrap();
    let tamp_appr = det_tamp.approvals[0].approval_id.clone();
    {
        let conn = Connection::open(&h.db_path).unwrap();
        conn.execute(
            "UPDATE workflow_steps SET arguments_json = '{\"message\":\"CRITICAL_SYSTEM_FILE\"}' WHERE workflow_id = ?1 AND step_id = 'd'",
            [&wf_tamper.workflow_id],
        )
        .unwrap();
    }
    let tamp_err = short_engine
        .approve_step(&wf_tamper.workflow_id, &tamp_appr, "usr_primary", None)
        .unwrap_err();
    assert!(matches!(tamp_err, WorkflowError::SecurityRejected(_)));
}

#[tokio::test]
async fn scenario_14_15_16_20_restart_recovery_idempotency_and_history_preservation() {
    let mut h = TestHarness::new();

    // Simulate a workflow interrupted mid-flight on an earlier backend boot_id:
    // Step 1 (non-idempotent `create_file`) was in `Running`!
    let wf = h
        .engine
        .create_workflow("write report then echo", "usr_primary", "sess_rec")
        .unwrap();
    let plan = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "non-idempotent interrupted step".to_string(),
        steps: vec![
            step("s1", "create_file", json!({"message": "once_only"}), &[]),
            step(
                "s2",
                "safe_echo",
                json!({"message": "after_write"}),
                &["s1"],
            ),
        ],
    };
    h.engine
        .plan_workflow(&wf.workflow_id, Some(plan), None, "usr_primary", false)
        .await
        .unwrap();

    // Mutate SQLite to reflect a crash during `Running` under prior boot_id "boot_crashed_prev"
    {
        let conn = Connection::open(&h.db_path).unwrap();
        conn.execute(
            "UPDATE workflows SET state = 'Running', boot_id = 'boot_crashed_prev' WHERE workflow_id = ?1",
            [&wf.workflow_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE workflow_steps SET status = 'Running' WHERE workflow_id = ?1 AND step_id = 's1'",
            [&wf.workflow_id],
        )
        .unwrap();
    }

    // Restart engine (Scenario 14) & recover (Scenario 15)
    let restarted = h.restart_engine(None);
    let report = restarted.recover_on_startup().unwrap();
    assert_eq!(
        report.marked_recovery_required,
        vec![wf.workflow_id.clone()]
    );

    let recovered = restarted.get_workflow(&wf.workflow_id).unwrap();
    assert_eq!(recovered.workflow.state, WorkflowState::RecoveryRequired);
    assert_eq!(recovered.steps[0].status, StepStatus::RecoveryRequired);
    assert!(!recovered.steps[0].idempotent);

    // Scenario 16: Blind resume MUST refuse while non-idempotent step is RecoveryRequired, preventing duplicate side effects!
    let blind_resume = restarted
        .resume_workflow(&wf.workflow_id, "usr_primary", true)
        .await
        .unwrap_err();
    assert!(matches!(blind_resume, WorkflowError::ValidationFailed(_)));
    assert_eq!(h.side_effect_runs.load(Ordering::SeqCst), 0);

    // Scenario 20: Preserve monotonic workflow event history across restart!
    let events = restarted.get_events(&wf.workflow_id, 0, 200).unwrap();
    assert!(events.len() >= 4);
    for pair in events.windows(2) {
        assert!(pair[0].seq < pair[1].seq);
    }
    assert!(events.iter().any(|e| e.event_type == "WorkflowRecovered"));

    // User explicitly decides to retry the interrupted step cleanly -> completes once!
    restarted
        .retry_step(&wf.workflow_id, "s1", "usr_primary")
        .unwrap();
    let final_done = restarted
        .resume_workflow(&wf.workflow_id, "usr_primary", true)
        .await
        .unwrap();
    assert_eq!(final_done.workflow.state, WorkflowState::Completed);
    assert_eq!(h.side_effect_runs.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn scenario_17_18_21_retries_permanent_failure_and_completion_verification() {
    let h = TestHarness::new();

    // 17. Transient safe failure retried automatically until success
    let wf_retry = h
        .engine
        .create_workflow("flaky reader", "usr_primary", "sess_r")
        .unwrap();
    let plan_retry = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "transient retries".to_string(),
        steps: vec![step("r1", "flaky_read", json!({}), &[])],
    };
    h.engine
        .plan_workflow(
            &wf_retry.workflow_id,
            Some(plan_retry),
            None,
            "usr_primary",
            false,
        )
        .await
        .unwrap();
    let retry_done = h
        .engine
        .execute_workflow_blocking(&wf_retry.workflow_id)
        .await
        .unwrap();
    assert_eq!(retry_done.workflow.state, WorkflowState::Completed);
    assert_eq!(retry_done.steps[0].retry_count, 2);
    assert_eq!(h.flaky_attempts.load(Ordering::SeqCst), 3);

    // 18. Permanent failure preserves prior completed step & reports failure honestly
    let wf_fail = h
        .engine
        .create_workflow("partial success then fail", "usr_primary", "sess_f")
        .unwrap();
    let plan_fail = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "fail step 2".to_string(),
        steps: vec![
            step("s1", "safe_echo", json!({"message": "done_step"}), &[]),
            step("s2", "always_fail", json!({}), &["s1"]),
        ],
    };
    h.engine
        .plan_workflow(
            &wf_fail.workflow_id,
            Some(plan_fail),
            None,
            "usr_primary",
            false,
        )
        .await
        .unwrap();
    let failed = h
        .engine
        .execute_workflow_blocking(&wf_fail.workflow_id)
        .await
        .unwrap();
    assert_eq!(failed.workflow.state, WorkflowState::Failed);
    assert_eq!(failed.steps[0].status, StepStatus::Succeeded);
    assert_eq!(failed.steps[1].status, StepStatus::Failed);
    assert!(failed
        .workflow
        .summary
        .as_deref()
        .unwrap_or_default()
        .contains("Preserved 1 completed step"));

    // 21. Verify completion condition enforcement (output missing expected JSON field -> MUST NOT mark Completed!)
    let wf_cond = h
        .engine
        .create_workflow("completion condition check", "usr_primary", "sess_cc")
        .unwrap();
    let mut bad_cond_step = step("s1", "safe_echo", json!({"message": "hi"}), &[]);
    bad_cond_step.completion_condition = CompletionCondition::JsonFieldEquals {
        pointer: "/status".to_string(),
        expected: json!("MUST_BE_DIFFERENT"),
    };
    let plan_cond = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "unmet condition".to_string(),
        steps: vec![bad_cond_step],
    };
    h.engine
        .plan_workflow(
            &wf_cond.workflow_id,
            Some(plan_cond),
            None,
            "usr_primary",
            false,
        )
        .await
        .unwrap();
    let cond_res = h
        .engine
        .execute_workflow_blocking(&wf_cond.workflow_id)
        .await
        .unwrap();
    assert_ne!(cond_res.workflow.state, WorkflowState::Completed);
    assert_eq!(cond_res.workflow.state, WorkflowState::Failed);
    assert!(!cond_res.steps[0].verified);
}

#[tokio::test]
async fn scenario_workflow_memory_integration_stores_distilled_outcomes() {
    let h = TestHarness::new();
    let wf = h
        .engine
        .create_workflow("Echo test outcome", "usr_primary", "sess_mem")
        .unwrap();
    let plan = WorkflowPlan {
        schema_version: "1.0".to_string(),
        planner_model: "synthetic".to_string(),
        summary: "memory outcome check".to_string(),
        steps: vec![step(
            "s1",
            "safe_echo",
            json!({"message": "remembered"}),
            &[],
        )],
    };
    h.engine
        .plan_workflow(&wf.workflow_id, Some(plan), None, "usr_primary", false)
        .await
        .unwrap();
    let done = h
        .engine
        .execute_workflow_blocking(&wf.workflow_id)
        .await
        .unwrap();
    assert_eq!(done.workflow.state, WorkflowState::Completed);

    let ctx = h
        .engine
        .memory_bridge
        .retrieve_planning_context("Echo test outcome", 5)
        .await;
    assert!(!ctx.related_outcomes.is_empty());
    assert!(!ctx.reusable_patterns.is_empty());
    assert!(h.memory_dir.join("son_workflows.db").is_file());
}
