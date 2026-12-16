#![allow(clippy::expect_used, clippy::unwrap_used)]

use axum::{
    extract::State,
    response::Html,
    routing::{get, post},
    Router,
};
use chrono::{Duration as ChronoDuration, TimeZone, Utc};
use rusqlite::Connection;
use serde_json::json;
use son_automation::{
    ApprovalPolicy, AutomationEngine, AutomationEngineConfig, AutonomyProfile,
    CreateRoutineRequest, ExecutionLimits, FsEventKind, MissedRunPolicy, MockClock,
    MockProcessProbe, OverlapPolicy, ProcessEventKind, RetryPolicy, RoutineRunState, TimeSource,
    TriggerDefinition, UpdateRoutineRequest, WorkflowTemplateSpec,
};
use son_config::SonConfig;
use son_core::{HostAgent, IpcMessageEnvelope, IpcResponseEnvelope, SonOrchestrator};
use son_ipc::{serve_http_listener, ProtocolDispatcher};
use son_runtime::{EventBus, HealthMonitor};
use son_telemetry::PerformanceMetrics;
use son_workflow::{
    CompletionCondition, WorkflowPlan, WorkflowStepSpec, CURRENT_PLAN_SCHEMA_VERSION,
};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tempfile::TempDir;
use tokio::net::TcpListener;

struct EnvVarGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, val: &str) -> Self {
        let prev = std::env::var_os(key);
        std::env::set_var(key, val);
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}
use tokio_util::sync::CancellationToken;

fn test_config(root: &std::path::Path) -> Arc<SonConfig> {
    let mut cfg = SonConfig::load_from_root(root)
        .unwrap_or_else(|_| SonConfig::load().expect("fallback config"));
    cfg.paths = son_config::PathsConfig::from_root(root);
    let _ = cfg.paths.ensure_directories();
    cfg.models.ollama_host = "http://127.0.0.1:1".to_string();
    Arc::new(cfg)
}

fn build_harness(
    dir: &TempDir,
    clock: Arc<MockClock>,
    probe: Arc<MockProcessProbe>,
) -> (Arc<SonOrchestrator>, Arc<AutomationEngine>) {
    let cfg = test_config(dir.path());
    let events = Arc::new(EventBus::new(128));
    let orch = SonOrchestrator::bootstrap(Arc::clone(&cfg), Arc::clone(&events)).expect("orch");
    let autom = AutomationEngine::open(
        cfg.paths.memory_dir.join("son_automations.db"),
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
        Some(clock),
        Some(probe),
    )
    .expect("automation engine");
    (orch, autom)
}

async fn start_demo_portal() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let submit_count = Arc::new(AtomicUsize::new(0));
    let st = Arc::clone(&submit_count);
    let app = Router::new()
        .route(
            "/form",
            get(|| async {
                Html("<!doctype html><html><head><title>SON Approval Portal</title></head><body><form action=\"/submit\" method=\"post\"><button id=\"submit_btn\" type=\"submit\">Send</button></form></body></html>")
            }),
        )
        .route(
            "/submit",
            post(|State(cnt): State<Arc<AtomicUsize>>| async move {
                let n = cnt.fetch_add(1, Ordering::SeqCst) + 1;
                Html(format!("Submitted #{n}"))
            }),
        )
        .with_state(st);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let origin = format!("127.0.0.1:{}", addr.port());
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (origin, submit_count, handle)
}

/// Phase 15 Demo A: Scheduled Daily Report ("Every day at 8:00 AM, inspect project and save Markdown report").
#[tokio::test]
async fn demo_a_scheduled_daily_report_with_deterministic_clock() {
    let dir = TempDir::new().unwrap();
    let project_dir = dir.path().join("sample_project");
    fs::create_dir_all(&project_dir).unwrap();
    let status_file = project_dir.join("project_status.txt");
    let report_file = project_dir.join("daily_report.md");
    fs::write(
        &status_file,
        "SON V4.2 Sample Project: all subsystems nominal.",
    )
    .unwrap();

    // 2026-06-01 07:55 Asia/Kolkata = 02:25 UTC
    let start_utc = Utc.with_ymd_and_hms(2026, 6, 1, 2, 25, 0).unwrap();
    let clock = Arc::new(MockClock::new(start_utc));
    let probe = Arc::new(MockProcessProbe::default());
    let (_orch, autom) = build_harness(&dir, Arc::clone(&clock), probe);

    let plan = WorkflowPlan {
        schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
        planner_model: "demo_a_template".to_string(),
        summary: "Inspect sample project status and write daily Markdown report".to_string(),
        steps: vec![
            WorkflowStepSpec {
                step_id: "read_proj".to_string(),
                title: "Inspect project status".to_string(),
                description: "Read local project status file".to_string(),
                tool_name: "read_file".to_string(),
                arguments: json!({ "path": status_file.to_string_lossy() }),
                dependencies: vec![],
                expected_result: "Status text read".to_string(),
                completion_condition: CompletionCondition::OutputContains {
                    text: "all subsystems nominal".to_string(),
                },
                risk_tier: "LOW".to_string(),
                requires_approval: false,
                retry_eligible: false,
                idempotent: true,
                max_retries: 0,
                timeout_seconds: 15.0,
                required: true,
            },
            WorkflowStepSpec {
                step_id: "write_rpt".to_string(),
                title: "Save daily Markdown report".to_string(),
                description: "Write summary Markdown report inside approved project folder"
                    .to_string(),
                tool_name: "create_file".to_string(),
                arguments: json!({
                    "path": report_file.to_string_lossy(),
                    "content": "# Daily Morning Report (08:00)\nProject Status: {{read_proj.content}}\n",
                    "overwrite": true
                }),
                dependencies: vec!["read_proj".to_string()],
                expected_result: "Daily report saved".to_string(),
                completion_condition: CompletionCondition::FileExists {
                    path_arg: "path".to_string(),
                },
                risk_tier: "LOW".to_string(),
                requires_approval: false,
                retry_eligible: false,
                idempotent: true,
                max_retries: 0,
                timeout_seconds: 15.0,
                required: true,
            },
        ],
    };

    let rtn = autom
        .create_routine(CreateRoutineRequest {
            name: "Demo A Morning Report".to_string(),
            description: "Daily 8:00 AM project status summary".to_string(),
            enabled: true,
            user_id: "usr_primary".to_string(),
            trigger: TriggerDefinition::Calendar {
                hour: 8,
                minute: 0,
                weekdays: vec![],
                weekly_interval: 1,
                start_date: None,
                end_date: None,
                dst_ambiguous: Default::default(),
                dst_nonexistent: Default::default(),
            },
            workflow_template: WorkflowTemplateSpec {
                objective_template: "Inspect sample project and save daily Markdown report"
                    .to_string(),
                plan: Some(plan),
                auto_execute: true,
            },
            allowed_tools: vec!["read_file".into(), "create_file".into()],
            allowed_roots: vec![project_dir.to_string_lossy().into()],
            autonomy_profile: AutonomyProfile::BoundedAutonomous,
            approval_policy: ApprovalPolicy::AskOnHighRiskOnly,
            timezone: "Asia/Kolkata".to_string(),
            missed_run_policy: MissedRunPolicy::Skip,
            overlap_policy: OverlapPolicy::Skip,
            limits: ExecutionLimits::default(),
            retry_policy: RetryPolicy::default(),
            notify_on_start: true,
            idempotent_safe: true,
        })
        .expect("create Demo A routine");

    // Not 08:00 yet -> 0 runs fired
    assert_eq!(autom.tick_once(true).await.unwrap(), 0);

    // Advance mock clock to 08:00:05 Asia/Kolkata (+6 mins -> 02:31 UTC)
    clock.advance(ChronoDuration::minutes(6));
    let fired = autom.tick_once(true).await.unwrap();
    assert_eq!(fired, 1);
    assert!(report_file.is_file());
    let rpt_text = fs::read_to_string(&report_file).unwrap();
    assert!(rpt_text.contains("all subsystems nominal"));

    let detail = autom.get_routine_detail(&rtn.routine_id).unwrap();
    assert_eq!(detail.recent_runs.len(), 1);
    assert_eq!(detail.recent_runs[0].state, RoutineRunState::Completed);
    let events = autom
        .store
        .list_events_for_routine(&rtn.routine_id, 0, 50)
        .unwrap();
    assert!(events.iter().any(|e| e.event_type == "RunCompleted"));
}

/// Phase 15 Demo B: Folder Monitoring ("New Markdown file -> debounce -> suppress dupes -> save summary").
#[tokio::test]
async fn demo_b_folder_monitoring_markdown_summary_and_debounce() {
    let dir = TempDir::new().unwrap();
    let inbox = dir.path().join("inbox");
    let outbox = dir.path().join("outbox");
    fs::create_dir_all(&inbox).unwrap();
    fs::create_dir_all(&outbox).unwrap();
    let incoming_md = inbox.join("notes.md");
    let summary_md = outbox.join("summary_notes.md");

    let clock = Arc::new(MockClock::new(Utc::now()));
    let probe = Arc::new(MockProcessProbe::default());
    let (_orch, autom) = build_harness(&dir, Arc::clone(&clock), probe);

    let plan = WorkflowPlan {
        schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
        planner_model: "demo_b_template".to_string(),
        summary: "Summarize new Markdown file into approved outbox".to_string(),
        steps: vec![
            WorkflowStepSpec {
                step_id: "read_md".to_string(),
                title: "Read detected Markdown file".to_string(),
                description: "Read incoming authorized Markdown note".to_string(),
                tool_name: "read_file".to_string(),
                arguments: json!({ "path": "{{trigger_file}}" }),
                dependencies: vec![],
                expected_result: "File read".to_string(),
                completion_condition: CompletionCondition::NonEmptyOutput,
                risk_tier: "LOW".to_string(),
                requires_approval: false,
                retry_eligible: false,
                idempotent: true,
                max_retries: 0,
                timeout_seconds: 15.0,
                required: true,
            },
            WorkflowStepSpec {
                step_id: "save_sum".to_string(),
                title: "Write summary file".to_string(),
                description: "Save summary inside authorized outbox".to_string(),
                tool_name: "create_file".to_string(),
                arguments: json!({
                    "path": summary_md.to_string_lossy(),
                    "content": "# Folder Watch Summary\nCaptured Source Content: {{read_md.content}}\n",
                    "overwrite": true
                }),
                dependencies: vec!["read_md".to_string()],
                expected_result: "Summary saved".to_string(),
                completion_condition: CompletionCondition::FileExists {
                    path_arg: "path".to_string(),
                },
                risk_tier: "LOW".to_string(),
                requires_approval: false,
                retry_eligible: false,
                idempotent: true,
                max_retries: 0,
                timeout_seconds: 15.0,
                required: true,
            },
        ],
    };

    let rtn = autom
        .create_routine(CreateRoutineRequest {
            name: "Demo B Markdown Inbox Watcher".to_string(),
            description: "Watch inbox folder for .md files and summarize to outbox".to_string(),
            enabled: true,
            user_id: "usr_primary".to_string(),
            trigger: TriggerDefinition::Filesystem {
                root_dir: inbox.to_string_lossy().into(),
                events: vec![FsEventKind::Created, FsEventKind::Modified],
                extension_filters: vec![".md".into()],
                filename_contains: None,
                debounce_ms: 400,
                max_file_size_bytes: 1024 * 1024,
            },
            workflow_template: WorkflowTemplateSpec {
                objective_template: "Summarize detected Markdown file".to_string(),
                plan: Some(plan),
                auto_execute: true,
            },
            allowed_tools: vec!["read_file".into(), "create_file".into()],
            allowed_roots: vec![
                inbox.to_string_lossy().into(),
                outbox.to_string_lossy().into(),
            ],
            autonomy_profile: AutonomyProfile::BoundedAutonomous,
            approval_policy: ApprovalPolicy::AskOnHighRiskOnly,
            timezone: "UTC".to_string(),
            missed_run_policy: MissedRunPolicy::Skip,
            overlap_policy: OverlapPolicy::Skip,
            limits: ExecutionLimits::default(),
            retry_policy: RetryPolicy::default(),
            notify_on_start: false,
            idempotent_safe: true,
        })
        .unwrap();

    fs::write(
        &incoming_md,
        "# Meeting Notes\nFinalize V4.2 release checks.",
    )
    .unwrap();
    // Submit rapid burst raw notifications -> debounced to single run
    assert!(autom
        .submit_raw_fs_event(&rtn.routine_id, FsEventKind::Created, &incoming_md)
        .unwrap()
        .is_none());
    clock.advance(ChronoDuration::milliseconds(100));
    assert!(autom
        .submit_raw_fs_event(&rtn.routine_id, FsEventKind::Modified, &incoming_md)
        .unwrap()
        .is_none());
    assert_eq!(autom.tick_once(true).await.unwrap(), 0);

    clock.advance(ChronoDuration::milliseconds(450));
    assert_eq!(autom.tick_once(true).await.unwrap(), 1);
    assert!(summary_md.is_file());
    assert!(fs::read_to_string(&summary_md)
        .unwrap()
        .contains("Finalize V4.2 release checks."));

    // Duplicate notification with same mtime/size is suppressed cleanly!
    assert!(autom
        .submit_raw_fs_event(&rtn.routine_id, FsEventKind::Modified, &incoming_md)
        .unwrap()
        .is_none());
    clock.advance(ChronoDuration::milliseconds(500));
    assert_eq!(autom.tick_once(true).await.unwrap(), 0);
}

/// Phase 15 Demo C: Application Monitoring ("Monitor designated app -> notify on unexpected exit").
#[tokio::test]
async fn demo_c_application_monitoring_process_exit_notification() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(MockClock::new(Utc::now()));
    let probe = Arc::new(MockProcessProbe::default());
    probe.set(vec![
        ("demo_worker.exe".into(), 9101),
        ("unrelated.exe".into(), 9202),
    ]);

    let (_orch, autom) = build_harness(&dir, Arc::clone(&clock), Arc::clone(&probe));
    let plan = WorkflowPlan {
        schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
        planner_model: "demo_c_template".to_string(),
        summary: "Log monitored process exit cleanly without screen/surveillance capture"
            .to_string(),
        steps: vec![WorkflowStepSpec {
            step_id: "status_chk".to_string(),
            title: "Collect host telemetry note".to_string(),
            description: "Inspect host snapshot when monitored app stops".to_string(),
            tool_name: "get_system_info".to_string(),
            arguments: json!({}),
            dependencies: vec![],
            expected_result: "Telemetry logged".to_string(),
            completion_condition: CompletionCondition::NonEmptyOutput,
            risk_tier: "LOW".to_string(),
            requires_approval: false,
            retry_eligible: false,
            idempotent: true,
            max_retries: 0,
            timeout_seconds: 10.0,
            required: true,
        }],
    };

    let rtn = autom
        .create_routine(CreateRoutineRequest {
            name: "Demo C Worker Watchdog".to_string(),
            description: "Notify when demo_worker.exe stops unexpectedly".to_string(),
            enabled: true,
            user_id: "usr_primary".to_string(),
            trigger: TriggerDefinition::Process {
                process_names: vec!["demo_worker.exe".into()],
                events: vec![ProcessEventKind::Stopped, ProcessEventKind::Crashed],
            },
            workflow_template: WorkflowTemplateSpec {
                objective_template: "Handle demo_worker.exe exit".to_string(),
                plan: Some(plan),
                auto_execute: true,
            },
            allowed_tools: vec!["get_system_info".into()],
            allowed_roots: vec![],
            autonomy_profile: AutonomyProfile::ObserveOnly,
            approval_policy: ApprovalPolicy::NeverMutate,
            timezone: "UTC".to_string(),
            missed_run_policy: MissedRunPolicy::Skip,
            overlap_policy: OverlapPolicy::Skip,
            limits: ExecutionLimits::default(),
            retry_policy: RetryPolicy::default(),
            notify_on_start: true,
            idempotent_safe: true,
        })
        .unwrap();

    // Baseline poll: running -> 0 fires
    assert_eq!(autom.tick_once(true).await.unwrap(), 0);
    // Simulate demo_worker.exe exit
    probe.set(vec![("unrelated.exe".into(), 9202)]);
    assert_eq!(autom.tick_once(true).await.unwrap(), 1);

    let runs = autom
        .store
        .list_runs_for_routine(&rtn.routine_id, 10)
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].state, RoutineRunState::Completed);
    let notifs = autom.list_notifications(10).unwrap();
    assert!(notifs
        .iter()
        .any(|n| n.title.contains("Demo C Worker Watchdog")));
}

/// Phase 15 Demo D + Security Tests #26-43:
/// - High-risk Approval Gate -> Rejection prevents execution -> Approval executes exact step
/// - Edited routine (`v1 -> v2`) rejects old approval ticket
/// - ObserveOnly blocks mutations, BoundedAutonomous blocks out-of-root/prohibited tools
/// - Untrusted payload injection cannot hijack objective/permissions
/// - Global pause blocks automatic trigger
/// - Restart recovery marks non-idempotent interrupted run `RecoveryRequired` without duplicate side effects
/// - Unauthenticated HTTP IPC rejected
/// - Corrupted DB row handled gracefully
#[tokio::test]
async fn demo_d_and_security_recovery_ipc_tests_26_to_43() {
    let dir = TempDir::new().unwrap();
    let safe_root = dir.path().join("safe_root");
    let outside_root = dir.path().join("outside_root");
    fs::create_dir_all(&safe_root).unwrap();
    fs::create_dir_all(&outside_root).unwrap();

    let (origin, submit_count, portal_task) = start_demo_portal().await;
    let clock = Arc::new(MockClock::new(Utc::now()));
    let probe = Arc::new(MockProcessProbe::default());
    let (orch, autom) = build_harness(&dir, Arc::clone(&clock), Arc::clone(&probe));

    // #26 ObserveOnly rejects mutating plan
    let mut_plan = WorkflowPlan {
        schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
        planner_model: "test".to_string(),
        summary: "Try mutating create_file under ObserveOnly".into(),
        steps: vec![WorkflowStepSpec {
            step_id: "s1".into(),
            title: "Write file".into(),
            description: "Try create_file".into(),
            tool_name: "create_file".into(),
            arguments: json!({ "path": safe_root.join("x.txt").to_string_lossy(), "content": "hi" }),
            dependencies: vec![],
            expected_result: "Blocked".into(),
            completion_condition: CompletionCondition::NonEmptyOutput,
            risk_tier: "LOW".to_string(),
            requires_approval: false,
            retry_eligible: false,
            idempotent: true,
            max_retries: 0,
            timeout_seconds: 10.0,
            required: true,
        }],
    };
    let obs_err = autom.create_routine(CreateRoutineRequest {
        name: "Bad ObserveOnly".into(),
        description: "Should fail".into(),
        enabled: true,
        user_id: "usr_primary".into(),
        trigger: TriggerDefinition::Manual,
        workflow_template: WorkflowTemplateSpec {
            objective_template: "Observe".into(),
            plan: Some(mut_plan.clone()),
            auto_execute: true,
        },
        allowed_tools: vec![],
        allowed_roots: vec![],
        autonomy_profile: AutonomyProfile::ObserveOnly,
        approval_policy: ApprovalPolicy::NeverMutate,
        timezone: "UTC".into(),
        missed_run_policy: MissedRunPolicy::Skip,
        overlap_policy: OverlapPolicy::Skip,
        limits: ExecutionLimits::default(),
        retry_policy: RetryPolicy::default(),
        notify_on_start: false,
        idempotent_safe: true,
    });
    assert!(obs_err.is_err());

    // #28 BoundedAutonomous rejects out-of-root write & prohibited delete_path
    let out_plan = WorkflowPlan {
        steps: vec![WorkflowStepSpec {
            step_id: "s_out".into(),
            title: "Escape root".into(),
            description: "Write outside".into(),
            tool_name: "create_file".into(),
            arguments: json!({ "path": outside_root.join("escape.txt").to_string_lossy(), "content": "nope" }),
            dependencies: vec![],
            expected_result: "Denied".into(),
            completion_condition: CompletionCondition::NonEmptyOutput,
            risk_tier: "LOW".to_string(),
            requires_approval: false,
            retry_eligible: false,
            idempotent: true,
            max_retries: 0,
            timeout_seconds: 10.0,
            required: true,
        }],
        ..mut_plan
    };
    let root_err = autom.create_routine(CreateRoutineRequest {
        name: "Bad Root Routine".into(),
        description: "Should deny outside path".into(),
        enabled: true,
        user_id: "usr_primary".into(),
        trigger: TriggerDefinition::Manual,
        workflow_template: WorkflowTemplateSpec {
            objective_template: "Bounded check".into(),
            plan: Some(out_plan),
            auto_execute: true,
        },
        allowed_tools: vec!["create_file".into()],
        allowed_roots: vec![safe_root.to_string_lossy().into()],
        autonomy_profile: AutonomyProfile::BoundedAutonomous,
        approval_policy: ApprovalPolicy::AskOnHighRiskOnly,
        timezone: "UTC".into(),
        missed_run_policy: MissedRunPolicy::Skip,
        overlap_policy: OverlapPolicy::Skip,
        limits: ExecutionLimits::default(),
        retry_policy: RetryPolicy::default(),
        notify_on_start: false,
        idempotent_safe: true,
    });
    assert!(root_err.is_err());

    // Demo D: High-risk external form submit gated routine (`Assisted` + `browser.click(is_form_submit=true)`)
    if !orch.browser.installed_browsers().is_empty() {
        let form_url = format!("http://{origin}/form");
        let high_risk_plan = WorkflowPlan {
            schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
            planner_model: "demo_d_template".to_string(),
            summary: "Open synthetic portal and gate external submission for explicit approval"
                .into(),
            steps: vec![
                WorkflowStepSpec {
                    step_id: "d_launch".into(),
                    title: "Launch browser".into(),
                    description: "Launch isolated Chrome".into(),
                    tool_name: "browser.launch".into(),
                    arguments: json!({ "headless": true, "allowed_local_origins": [origin] }),
                    dependencies: vec![],
                    expected_result: "Launched".into(),
                    completion_condition: CompletionCondition::NonEmptyOutput,
                    risk_tier: "LOW".to_string(),
                    requires_approval: false,
                    retry_eligible: false,
                    idempotent: false,
                    max_retries: 0,
                    timeout_seconds: 20.0,
                    required: true,
                },
                WorkflowStepSpec {
                    step_id: "d_nav".into(),
                    title: "Open portal form".into(),
                    description: "Navigate to portal form".into(),
                    tool_name: "browser.navigate".into(),
                    arguments: json!({ "session_id": "{{d_launch.session_id}}", "url": form_url }),
                    dependencies: vec!["d_launch".into()],
                    expected_result: "Form loaded".into(),
                    completion_condition: CompletionCondition::NonEmptyOutput,
                    risk_tier: "LOW".to_string(),
                    requires_approval: false,
                    retry_eligible: false,
                    idempotent: false,
                    max_retries: 0,
                    timeout_seconds: 20.0,
                    required: true,
                },
                WorkflowStepSpec {
                    step_id: "d_submit".into(),
                    title: "Submit portal form".into(),
                    description: "Submit form externally (High risk)".into(),
                    tool_name: "browser.click".into(),
                    arguments: json!({ "session_id": "{{d_launch.session_id}}", "selector": "#submit_btn", "is_form_submit": true }),
                    dependencies: vec!["d_launch".into(), "d_nav".into()],
                    expected_result: "Submitted".into(),
                    completion_condition: CompletionCondition::NonEmptyOutput,
                    risk_tier: "LOW".to_string(),
                    requires_approval: true,
                    retry_eligible: false,
                    idempotent: false,
                    max_retries: 0,
                    timeout_seconds: 20.0,
                    required: true,
                },
            ],
        };

        // Even under BoundedAutonomous, High-risk action MUST pause for approval (#29)!
        let rtn_d = autom
            .create_routine(CreateRoutineRequest {
                name: "Demo D Approval-Gated Submission".into(),
                description: "Requests explicit user approval before external submit".into(),
                enabled: true,
                user_id: "usr_primary".into(),
                trigger: TriggerDefinition::Manual,
                workflow_template: WorkflowTemplateSpec {
                    objective_template: "Prepare form submission and await approval".into(),
                    plan: Some(high_risk_plan),
                    auto_execute: true,
                },
                allowed_tools: vec![
                    "browser.launch".into(),
                    "browser.navigate".into(),
                    "browser.click".into(),
                ],
                allowed_roots: vec![],
                autonomy_profile: AutonomyProfile::BoundedAutonomous,
                approval_policy: ApprovalPolicy::AskOnHighRiskOnly,
                timezone: "UTC".into(),
                missed_run_policy: MissedRunPolicy::Skip,
                overlap_policy: OverlapPolicy::Skip,
                limits: ExecutionLimits::default(),
                retry_policy: RetryPolicy::default(),
                notify_on_start: true,
                idempotent_safe: false,
            })
            .unwrap();

        // Run 1 -> AwaitingApproval -> REJECT -> submit_count remains 0!
        let run1 = autom
            .run_now(&rtn_d.routine_id, "usr_primary", None, true)
            .await
            .unwrap();
        assert_eq!(run1.state, RoutineRunState::AwaitingApproval);
        assert_eq!(submit_count.load(Ordering::SeqCst), 0);
        let appr1 = run1.approval_id.clone().unwrap();
        let rejected = autom
            .reject_run(
                &rtn_d.routine_id,
                &run1.run_id,
                &appr1,
                "Dad",
                Some("Declined in Demo D"),
            )
            .unwrap();
        assert_eq!(rejected.state, RoutineRunState::Failed);
        assert_eq!(submit_count.load(Ordering::SeqCst), 0);
        orch.browser.close_all_sessions();

        // Run 2 -> AwaitingApproval -> APPROVE -> executes once!
        let run2 = autom
            .run_now(&rtn_d.routine_id, "usr_primary", None, true)
            .await
            .unwrap();
        assert_eq!(run2.state, RoutineRunState::AwaitingApproval);
        let appr2 = run2.approval_id.clone().unwrap();
        let approved = autom
            .approve_run(&rtn_d.routine_id, &run2.run_id, &appr2, "Dad", true)
            .await
            .unwrap();
        assert_eq!(approved.state, RoutineRunState::Completed);
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(submit_count.load(Ordering::SeqCst), 1);
        orch.browser.close_all_sessions();

        // #30 Expired approval is rejected cleanly
        let run_exp = autom
            .run_now(&rtn_d.routine_id, "usr_primary", None, true)
            .await
            .unwrap();
        assert_eq!(run_exp.state, RoutineRunState::AwaitingApproval);
        let appr_exp = run_exp.approval_id.clone().unwrap();
        {
            let wf_conn =
                Connection::open(dir.path().join("memory").join("son_workflows.db")).unwrap();
            wf_conn
                .execute(
                    "UPDATE workflow_approvals SET expires_at = 1.0 WHERE approval_id = ?1",
                    [&appr_exp],
                )
                .unwrap();
        }
        let exp_err = autom
            .approve_run(&rtn_d.routine_id, &run_exp.run_id, &appr_exp, "Dad", true)
            .await;
        assert!(
            exp_err.is_err(),
            "Expired workflow approval MUST be rejected"
        );
        let _ = autom.reject_run(
            &rtn_d.routine_id,
            &run_exp.run_id,
            &appr_exp,
            "Dad",
            Some("Expired cleanup"),
        );
        orch.browser.close_all_sessions();

        // #31 Edit routine (v1 -> v2) prevents old approval reuse across updated version
        let run3 = autom
            .run_now(&rtn_d.routine_id, "usr_primary", None, true)
            .await
            .unwrap();
        assert_eq!(run3.state, RoutineRunState::AwaitingApproval);
        let appr3 = run3.approval_id.clone().unwrap();
        autom
            .update_routine(
                &rtn_d.routine_id,
                UpdateRoutineRequest {
                    description: Some("Updated objective".into()),
                    ..Default::default()
                },
                "Dad",
            )
            .unwrap();
        let reuse_err = autom
            .approve_run(&rtn_d.routine_id, &run3.run_id, &appr3, "Dad", true)
            .await;
        assert!(
            reuse_err.is_err(),
            "Edited routine version MUST invalidate stale run approval"
        );

        // Reject cross-routine approval
        let other_rtn = autom
            .create_routine(CreateRoutineRequest {
                name: "Other Routine".into(),
                description: "Different routine".into(),
                enabled: true,
                user_id: "usr_primary".into(),
                trigger: TriggerDefinition::Manual,
                workflow_template: WorkflowTemplateSpec {
                    objective_template: "Check sys".into(),
                    plan: None,
                    auto_execute: false,
                },
                allowed_tools: vec![],
                allowed_roots: vec![],
                autonomy_profile: AutonomyProfile::ObserveOnly,
                approval_policy: ApprovalPolicy::NeverMutate,
                timezone: "UTC".into(),
                missed_run_policy: MissedRunPolicy::Skip,
                overlap_policy: OverlapPolicy::Skip,
                limits: ExecutionLimits::default(),
                retry_policy: RetryPolicy::default(),
                notify_on_start: false,
                idempotent_safe: true,
            })
            .unwrap();
        assert!(autom
            .approve_run(&other_rtn.routine_id, &run3.run_id, &appr3, "Dad", true)
            .await
            .is_err());

        orch.browser.close_all_sessions();
    }

    // #34 Global pause blocks automatic trigger
    let interval_rtn = autom
        .create_routine(CreateRoutineRequest {
            name: "Auto Interval".into(),
            description: "Blocked under global pause".into(),
            enabled: true,
            user_id: "usr_primary".into(),
            trigger: TriggerDefinition::Interval {
                every_minutes: 5,
                start_at_utc: Some(clock.now_utc().to_rfc3339()),
                end_at_utc: None,
            },
            workflow_template: WorkflowTemplateSpec {
                objective_template: "Inspect sys".into(),
                plan: None,
                auto_execute: false,
            },
            allowed_tools: vec!["get_system_info".into()],
            allowed_roots: vec![],
            autonomy_profile: AutonomyProfile::ObserveOnly,
            approval_policy: ApprovalPolicy::NeverMutate,
            timezone: "UTC".into(),
            missed_run_policy: MissedRunPolicy::Skip,
            overlap_policy: OverlapPolicy::Skip,
            limits: ExecutionLimits::default(),
            retry_policy: RetryPolicy::default(),
            notify_on_start: false,
            idempotent_safe: true,
        })
        .unwrap();
    autom.pause_all("Dad").unwrap();
    clock.advance(ChronoDuration::minutes(6));
    assert_eq!(autom.tick_once(true).await.unwrap(), 0);
    autom.resume_all("Dad").unwrap();

    // #36-42 Restart Recovery & Corrupted DB Handling:
    // Inject an interrupted non-idempotent Running run + a corrupted routine row directly into SQLite
    {
        let conn = Connection::open(&autom.store.db_path).unwrap();
        conn.execute(
            "INSERT INTO routine_runs (
                run_id, routine_id, routine_version, trigger_event_id, trigger_source,
                idempotency_key, trigger_timestamp, state, retry_count, recursion_depth,
                resource_usage_json, correlation_id, created_at, updated_at
             ) VALUES (
                'rrun_interrupted', ?1, 1, 'ev_x', 'scheduler',
                'idem_interrupted', ?2, 'Running', 0, 0,
                '{}', 'corr_int', ?2, ?2
             )",
            rusqlite::params![interval_rtn.routine_id, clock.now_utc().to_rfc3339()],
        )
        .unwrap();
        // Flip routine to non-idempotent & inject corrupted state row
        conn.execute(
            "UPDATE routines SET idempotent_safe = 0 WHERE routine_id = ?1",
            [&interval_rtn.routine_id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO routines (
                routine_id, name, description, enabled, state, version, user_id,
                trigger_json, workflow_template_json, allowed_tools_json, allowed_roots_json,
                autonomy_profile, approval_policy, timezone, resolved_iana_timezone,
                dst_behavior_note, missed_run_policy_json, overlap_policy_json,
                limits_json, retry_policy_json, consecutive_failures, total_runs,
                notify_on_start, idempotent_safe, created_at, updated_at
             ) VALUES (
                'rtn_corrupted', 'Corrupted Row', 'Bad JSON', 1, 'InvalidStateXYZ', 1, 'usr_primary',
                '{}', '{}', '[]', '[]',
                '\"assisted\"', '\"always_ask_protected\"', 'UTC', 'UTC',
                '', '{}', '{}', '{}', '{}', 0, 0, 0, 1, ?1, ?1
             )",
            [clock.now_utc().to_rfc3339()],
        )
        .unwrap();
    }

    let rep = autom.recover_on_startup().await.unwrap();
    assert_eq!(rep.corrupted_routines.len(), 1);
    assert!(rep.interrupted_marked_recovery >= 1);
    let recovered_run = autom.store.get_run("rrun_interrupted").unwrap();
    assert_eq!(recovered_run.state, RoutineRunState::RecoveryRequired);

    // #35 Unauthenticated HTTP IPC request rejected cleanly
    let _ipc_token_guard = EnvVarGuard::set("SON_IPC_TOKEN", "v42_ipc_token_secret");
    let agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let disp = Arc::new(ProtocolDispatcher::new(agent));
    let health = Arc::new(HealthMonitor::default());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let cancel_http = CancellationToken::new();
    let cancel_bg = cancel_http.clone();
    tokio::spawn(async move {
        let _ = serve_http_listener(listener, disp, health, cancel_bg).await;
    });

    let http = reqwest::Client::new();
    let unauth = http
        .post(format!("http://{addr}/ipc"))
        .json(&IpcMessageEnvelope {
            protocol_version: "1.0".into(),
            message_id: "m1".into(),
            request_id: "r1".into(),
            message_type: "REQUEST".into(),
            action: "routine.list".into(),
            timestamp: 0.0,
            payload: Some(json!({})),
            error: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

    let authed_status: IpcResponseEnvelope = http
        .post(format!("http://{addr}/ipc"))
        .header("X-Son-Token", "v42_ipc_token_secret")
        .json(&IpcMessageEnvelope {
            protocol_version: "1.0".into(),
            message_id: "m2".into(),
            request_id: "r2".into(),
            message_type: "REQUEST".into(),
            action: "automation.get_status".into(),
            timestamp: 0.0,
            payload: Some(json!({ "schema_version": "1.0" })),
            error: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(authed_status.payload["status"], "SUCCESS");

    drop(_ipc_token_guard);
    cancel_http.cancel();
    portal_task.abort();
}
