use serde_json::json;
use son_execution::{ActionExecutor, ExecutionRouter};
use son_memory::MemoryManager;
use son_models::{GpuManager, OllamaClient};
use son_runtime::EventBus;
use son_security::policy::RiskTier;
use son_security::{
    ApprovalManager, IdentityManager, SecurityAuditLogger, SecurityPolicyEngine, SessionManager,
};
use son_tools::{DefensiveToolRegistry, ToolCategory, ToolDefinition};
use son_windows::SystemMonitor;
use son_workflow::{
    CompletionCondition, WorkflowEngine, WorkflowEngineConfig, WorkflowPlan, WorkflowStepSpec,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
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
    registry.register(
        ToolDefinition {
            name: "get_system_info".to_string(),
            description: "Inspect host system status".to_string(),
            category: ToolCategory::Monitoring,
            execution_tier: "tier1_native".to_string(),
            risk_tier: RiskTier::Low,
            timeout_seconds: 15.0,
            requires_approval: false,
            parameters: HashMap::new(),
            required: vec![],
            enabled: true,
            is_mcp: false,
            mcp_server: None,
        },
        Some(Arc::new(|_| {
            Box::pin(async {
                let s = SystemMonitor::snapshot();
                Ok(json!({ "cpu_percent": s.cpu_percent, "ram_used_mb": s.ram_used_bytes / (1024 * 1024) }))
            })
        })),
    );
    policy.allow_tool("get_system_info");

    let executor = Arc::new(ActionExecutor::new(registry.clone(), Arc::clone(&policy)));
    let router = Arc::new(ExecutionRouter::new(registry.clone(), executor));
    let memory = Arc::new(MemoryManager::open(&memory_dir)?);
    let ollama = Arc::new(OllamaClient::new("http://localhost:11434"));
    let gpu = Arc::new(GpuManager::new());
    let events = Arc::new(EventBus::new(64));

    let engine = WorkflowEngine::open(
        &db_path,
        WorkflowEngineConfig::default(),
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
        "nomic-embed-text:latest",
        CancellationToken::new(),
    )?;

    let sys_before = SystemMonitor::snapshot();
    let gpu_before = engine.gpu.snapshot();

    // 1. Deterministic workflow create + validate + execute benchmark (10 iterations)
    let mut det_total_ms = Vec::new();
    for i in 0..10 {
        let t0 = Instant::now();
        let rec = engine.create_workflow(
            &format!("Check system info iteration {i}"),
            "usr_primary",
            "sess_bench",
        )?;
        let plan = WorkflowPlan {
            schema_version: "1.0".to_string(),
            planner_model: "deterministic_bench".to_string(),
            summary: "Single step benchmark".to_string(),
            steps: vec![WorkflowStepSpec {
                step_id: "s1".to_string(),
                title: "SysInfo".to_string(),
                description: "Read host telemetry".to_string(),
                tool_name: "get_system_info".to_string(),
                arguments: json!({}),
                dependencies: vec![],
                expected_result: "Host telemetry".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: true,
                idempotent: true,
                max_retries: 1,
                timeout_seconds: 15.0,
                required: true,
                completion_condition: CompletionCondition::NonEmptyOutput,
            }],
        };
        engine
            .plan_workflow(&rec.workflow_id, Some(plan), None, "usr_primary", false)
            .await?;
        engine.execute_workflow_blocking(&rec.workflow_id).await?;
        det_total_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }

    // 2. Live Ollama AI structured planning benchmark (if Ollama is running)
    let ollama_ok = engine.ollama.is_healthy().await;
    let mut ai_plan_ms: Option<f64> = None;
    let mut ai_plan_model: Option<String> = None;
    let mut ai_plan_err: Option<String> = None;
    if ollama_ok {
        let wf =
            engine.create_workflow("Inspect hardware system info", "usr_primary", "sess_ai")?;
        let t_ai = Instant::now();
        match engine
            .plan_workflow(
                &wf.workflow_id,
                None,
                Some("llama3.2:latest"),
                "usr_primary",
                false,
            )
            .await
        {
            Ok(detail) => {
                ai_plan_ms = Some(t_ai.elapsed().as_secs_f64() * 1000.0);
                ai_plan_model = detail.workflow.planner_model;
            }
            Err(e) => {
                ai_plan_ms = Some(t_ai.elapsed().as_secs_f64() * 1000.0);
                ai_plan_err = Some(e.to_string());
            }
        }
    }

    let sys_after = SystemMonitor::snapshot();
    let gpu_after = engine.gpu.snapshot();

    let out = json!({
        "hardware": {
            "gpu_name": gpu_before.device_name,
            "vram_total_mb": gpu_before.vram_total_mb,
            "vram_before_mb": gpu_before.vram_used_mb,
            "vram_after_mb": gpu_after.vram_used_mb,
            "ram_used_before_mb": sys_before.ram_used_bytes / (1024 * 1024),
            "ram_used_after_mb": sys_after.ram_used_bytes / (1024 * 1024),
            "ram_total_mb": sys_after.ram_total_bytes / (1024 * 1024),
        },
        "deterministic_workflow_iterations": det_total_ms.len(),
        "deterministic_avg_ms": det_total_ms.iter().sum::<f64>() / det_total_ms.len() as f64,
        "deterministic_min_ms": det_total_ms.iter().copied().fold(f64::INFINITY, f64::min),
        "deterministic_max_ms": det_total_ms.iter().copied().fold(0.0_f64, f64::max),
        "ollama_healthy": ollama_ok,
        "ai_plan_ms": ai_plan_ms,
        "ai_plan_model": ai_plan_model,
        "ai_plan_err": ai_plan_err,
        "telemetry": engine.telemetry_snapshot(),
    });
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
