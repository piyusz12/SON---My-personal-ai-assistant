use chrono::{Duration as ChronoDuration, Utc};
use serde_json::json;
use son_automation::{
    ApprovalPolicy, AutomationEngine, AutomationEngineConfig, AutonomyProfile,
    CreateRoutineRequest, ExecutionLimits, MissedRunPolicy, MockClock, MockProcessProbe,
    OverlapPolicy, RetryPolicy, TimeSource, TriggerDefinition, WorkflowTemplateSpec,
};
use son_config::SonConfig;
use son_core::SonOrchestrator;
use son_runtime::{EventBus, HealthMonitor};
use son_telemetry::PerformanceMetrics;
use son_windows::SystemMonitor;
use son_workflow::{
    CompletionCondition, WorkflowPlan, WorkflowStepSpec, CURRENT_PLAN_SCHEMA_VERSION,
};
use std::sync::Arc;
use std::time::Instant;
use tempfile::TempDir;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new()?;
    let mut cfg = match SonConfig::load_from_root(dir.path()) {
        Ok(c) => c,
        Err(_) => SonConfig::load()?,
    };
    cfg.paths = son_config::PathsConfig::from_root(dir.path());
    let _ = cfg.paths.ensure_directories();
    cfg.models.ollama_host = "http://127.0.0.1:1".to_string();
    let cfg = Arc::new(cfg);

    let events = Arc::new(EventBus::new(128));
    let orch = SonOrchestrator::bootstrap(Arc::clone(&cfg), Arc::clone(&events))?;
    let clock = Arc::new(MockClock::new(Utc::now()));
    let probe = Arc::new(MockProcessProbe::default());

    let t_open = Instant::now();
    let autom = AutomationEngine::open(
        cfg.paths.memory_dir.join("bench_automations.db"),
        AutomationEngineConfig::default(),
        Arc::clone(&orch.workflow),
        orch.registry.clone(),
        Arc::clone(&orch.policy),
        Arc::clone(&orch.identity),
        Arc::clone(&orch.sessions),
        Arc::clone(&orch.audit),
        events,
        Arc::new(PerformanceMetrics::new()),
        Arc::new(HealthMonitor::new()),
        Some(Arc::clone(&clock) as Arc<dyn son_automation::TimeSource>),
        Some(probe),
    )?;
    let open_ms = t_open.elapsed().as_secs_f64() * 1000.0;

    let sys_before = SystemMonitor::snapshot();

    let out_path = dir.path().join("bench_report.md");
    let plan = WorkflowPlan {
        schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
        planner_model: "bench".to_string(),
        summary: "Bench system check and report write".to_string(),
        steps: vec![
            WorkflowStepSpec {
                step_id: "b1".to_string(),
                title: "Sysinfo".to_string(),
                description: "Read sysinfo".to_string(),
                tool_name: "get_system_info".to_string(),
                arguments: json!({}),
                dependencies: vec![],
                expected_result: "ok".to_string(),
                completion_condition: CompletionCondition::NonEmptyOutput,
                risk_tier: "LOW".to_string(),
                requires_approval: false,
                retry_eligible: false,
                idempotent: true,
                max_retries: 0,
                timeout_seconds: 10.0,
                required: true,
            },
            WorkflowStepSpec {
                step_id: "b2".to_string(),
                title: "Write".to_string(),
                description: "Save report".to_string(),
                tool_name: "create_file".to_string(),
                arguments: json!({
                    "path": out_path.to_string_lossy(),
                    "content": "Bench routine ok",
                    "overwrite": true
                }),
                dependencies: vec!["b1".to_string()],
                expected_result: "saved".to_string(),
                completion_condition: CompletionCondition::FileExists {
                    path_arg: "path".to_string(),
                },
                risk_tier: "LOW".to_string(),
                requires_approval: false,
                retry_eligible: false,
                idempotent: true,
                max_retries: 0,
                timeout_seconds: 10.0,
                required: true,
            },
        ],
    };

    let t_create = Instant::now();
    let rtn = autom.create_routine(CreateRoutineRequest {
        name: "Bench Interval Routine".to_string(),
        description: "Synthetic benchmark routine".to_string(),
        enabled: true,
        user_id: "usr_primary".to_string(),
        trigger: TriggerDefinition::Interval {
            every_minutes: 5,
            start_at_utc: Some(clock.now_utc().to_rfc3339()),
            end_at_utc: None,
        },
        workflow_template: WorkflowTemplateSpec {
            objective_template: "Run bench".to_string(),
            plan: Some(plan),
            auto_execute: true,
        },
        allowed_tools: vec!["get_system_info".into(), "create_file".into()],
        allowed_roots: vec![dir.path().to_string_lossy().into()],
        autonomy_profile: AutonomyProfile::BoundedAutonomous,
        approval_policy: ApprovalPolicy::AskOnHighRiskOnly,
        timezone: "UTC".to_string(),
        missed_run_policy: MissedRunPolicy::Skip,
        overlap_policy: OverlapPolicy::Skip,
        limits: ExecutionLimits::default(),
        retry_policy: RetryPolicy::default(),
        notify_on_start: false,
        idempotent_safe: true,
    })?;
    let create_ms = t_create.elapsed().as_secs_f64() * 1000.0;

    let t_rec = Instant::now();
    let _ = autom.recover_on_startup().await?;
    let startup_recovery_ms = t_rec.elapsed().as_secs_f64() * 1000.0;

    let mut run_ms_samples = Vec::new();
    for _ in 0..5 {
        clock.advance(ChronoDuration::minutes(5));
        let t0 = Instant::now();
        let fired = autom.tick_once(true).await?;
        assert_eq!(fired, 1);
        run_ms_samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }

    let avg_run_ms = run_ms_samples.iter().sum::<f64>() / run_ms_samples.len() as f64;
    let status = autom.get_status()?;
    let sys_after = SystemMonitor::snapshot();

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "routine_id": rtn.routine_id,
            "automation_open_ms": open_ms,
            "routine_create_ms": create_ms,
            "startup_recovery_ms": startup_recovery_ms,
            "scheduled_tick_e2e_samples_ms": run_ms_samples,
            "scheduled_tick_e2e_avg_ms": avg_run_ms,
            "status": status,
            "ram_used_mb_before": sys_before.ram_used_bytes / (1024 * 1024),
            "ram_used_mb_after": sys_after.ram_used_bytes / (1024 * 1024),
        }))?
    );

    Ok(())
}
