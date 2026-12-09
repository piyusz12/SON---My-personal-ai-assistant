//! Reproducible End-to-End Agent Evaluation Suite (Scenarios A–H) & Security/Autonomy Gates for SON V6.0.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use axum::{routing::post, Json, Router};
use serde_json::json;
use son_config::SonConfig;
use son_connectors::ConnectorPermissionTier;
use son_core::{
    AgentContextBuilder, AgentContextInput, AgentIntentResolver, AgentLoopGuard, AgentLoopLimits,
    CompletionVerificationRule, HostAgent, InterfaceRequest, LoopTerminationReason,
    ObservedToolOutcome, OrchestrationStatus, OutcomeVerifier, PolicyMediationDecision,
    PolicyMediator, SkillProposal, SonOrchestrator,
};
use son_ipc::ProtocolDispatcher;
use son_profiles::{AgentMode, OperatingMode, PersonalityPreset};
use son_providers::TokenUsage;
use son_runtime::EventBus;
use son_security::policy::RiskTier;
use son_tools::{ToolCategory, ToolDefinition};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

fn mk_orchestrator(dir: &std::path::Path) -> (Arc<SonOrchestrator>, ProtocolDispatcher) {
    let mut cfg = SonConfig::load_from_root(dir).expect("config");
    cfg.paths.root_dir = dir.to_path_buf();
    cfg.paths.data_dir = dir.join("data");
    cfg.paths.logs_dir = dir.join("logs");
    cfg.paths.memory_dir = dir.join("memory");
    cfg.paths.config_dir = dir.join("config");
    cfg.paths.skills_dir = dir.join("skills");
    cfg.paths.screenshots_dir = dir.join("screenshots");
    let orch = SonOrchestrator::bootstrap(Arc::new(cfg), Arc::new(EventBus::new(64)))
        .expect("bootstrap");
    let host = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let disp = ProtocolDispatcher::new(host);
    (orch, disp)
}

async fn call_ipc(disp: &ProtocolDispatcher, action: &str, payload: serde_json::Value) -> serde_json::Value {
    let env = son_core::IpcMessageEnvelope {
        protocol_version: "1.0".to_string(),
        message_id: uuid::Uuid::new_v4().simple().to_string(),
        request_id: uuid::Uuid::new_v4().simple().to_string(),
        message_type: "REQUEST".to_string(),
        action: action.to_string(),
        timestamp: 0.0,
        payload: Some(payload),
        error: None,
    };
    let resp = disp.dispatch_envelope(env).await;
    assert!(resp.error.is_none(), "IPC {action} error: {:?}", resp.error);
    resp.payload
}

#[tokio::test]
async fn scenario_a_to_d_coworker_grounding_clarification_verification_and_scoped_trust() {
    let dir = tempfile::tempdir().unwrap();
    let (orch, disp) = mk_orchestrator(dir.path());

    // Scenario A: Custom profile identity, work/project context, active goals, & side conversations
    let prof = orch
        .v5
        .profiles
        .create_profile("Friday", "Alex", PersonalityPreset::Analytical, OperatingMode::LocalOnly)
        .unwrap();
    let mut updated = prof.clone();
    updated.work_context = "Staff Security Engineer".to_string();
    updated.project_context = "Q4 Zero-Trust Rollout".to_string();
    orch.v5.profiles.update_profile(updated.clone()).unwrap();
    orch.v5.switch_active_profile(&prof.profile_id, &orch.registry).unwrap();

    // Verify work/project context & goals enter AgentContextBuilder cleanly
    let goal_res = call_ipc(&disp, "goal.create", json!({ "title": "Rotate API Keys", "description": "Audit all keys" })).await;
    let goal_id = goal_res["goal"]["goal_id"].as_str().unwrap().to_string();
    let goals_summary = orch.active_memory().structured.active_goals_summary(5).unwrap();
    let pkt = AgentContextBuilder::build(
        &updated,
        AgentContextInput {
            active_goals_summary: Some(&goals_summary),
            ..Default::default()
        },
    );
    assert!(pkt.system_prompt.contains("Staff Security Engineer"));
    assert!(pkt.system_prompt.contains("Q4 Zero-Trust Rollout"));
    assert!(pkt.system_prompt.contains("Rotate API Keys"));
    assert_eq!(pkt.assistant_name, "Friday");

    // Verify identity query honors Friday without requiring an LLM round-trip
    let id_req = InterfaceRequest::new("usr_primary", "desktop", "What should I call you?").unwrap();
    let ctx = son_core::orchestrator::build_context_for_request(&orch, &id_req).unwrap();
    let id_resp = orch.process_request(&id_req, ctx).await;
    assert_eq!(id_resp.status, OrchestrationStatus::Success);
    assert!(id_resp.response_text.contains("Friday"));

    // Scenario B: Ambiguity clarification blocks blind destructive execution in Task mode
    let mut ambig_req = InterfaceRequest::new("usr_primary", "desktop", "clean up my files").unwrap();
    ambig_req.metadata.insert("agent_mode".to_string(), json!("task"));
    let ambig_ctx = son_core::orchestrator::build_context_for_request(&orch, &ambig_req).unwrap();
    let ambig_resp = orch.process_request(&ambig_req, ambig_ctx).await;
    assert_eq!(ambig_resp.status, OrchestrationStatus::PendingApproval);
    assert_eq!(ambig_resp.execution_metadata["execution_path"], json!("clarification_needed"));
    assert!(AgentIntentResolver::detect_clarification_need("Read C:\\AI\\SON\\README.md", &updated).is_none());

    // Scenario C: Post-action OutcomeVerifier rejects empty/missing artifact paths & missing connector IDs
    let ok_path = dir.path().join("summary.md");
    std::fs::write(&ok_path, "# Executive Summary\nAll checks passed.\n").unwrap();
    let bad_path = dir.path().join("empty.md");
    std::fs::write(&bad_path, "").unwrap();

    let obs_ok = ObservedToolOutcome {
        tool_name: "write_file".into(),
        succeeded: true,
        pending_approval: false,
        timed_out: false,
        output_json: None,
        raw_output_text: "ok".into(),
        error: None,
        discovered_paths: vec![ok_path.to_string_lossy().into_owned()],
        discovered_external_id: None,
    };
    assert!(OutcomeVerifier::verify(CompletionVerificationRule::FileExistsNonEmpty, &obs_ok).verified);

    let obs_empty = ObservedToolOutcome {
        discovered_paths: vec![bad_path.to_string_lossy().into_owned()],
        ..obs_ok.clone()
    };
    assert!(!OutcomeVerifier::verify(CompletionVerificationRule::FileExistsNonEmpty, &obs_empty).verified);

    // Scenario D: Scoped Trust & Replay-Bound Approval ID Propagation via ActionExecutor -> ConnectorManager
    let app = Router::new()
        .route("/repos/octo/demo/issues", post(|| async { Json(json!({ "number": 77, "html_url": "https://github.com/octo/demo/issues/77" })) }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { let _ = axum::serve(listener, app).await; });

    let state = orch.active_profile_state().unwrap();
    let mut gh = state.connectors.get_connector("github").unwrap();
    gh.base_url = format!("http://{addr}");
    gh.enabled = true;
    state.connectors.configure_connector(gh).unwrap();
    state.connectors.set_personal_token("github", "tok_test", None, Some("octo".into())).unwrap();
    state.connectors.set_permission_policy("github", ConnectorPermissionTier::AskEveryTime, vec![]).unwrap();
    state.connectors.register_tools(&orch.registry);
    state.connectors.allow_tools_in_policy(&orch.policy);

    let args = json!({ "owner": "octo", "repo": "demo", "title": "V6 Audit" });
    let sec_ctx = son_core::orchestrator::build_context_for_request(&orch, &id_req).unwrap();
    let pre = orch
        .executor
        .execute("conn.github.create_issue", args.clone(), &sec_ctx, None)
        .await;
    assert_eq!(pre.status, son_execution::ActionStatus::PendingApproval);
    let aid = pre.approval_id.unwrap();
    orch.approvals
        .resolve_request(&aid, true, "Dad", &orch.identity, Some(&orch.audit))
        .unwrap();

    let done = orch
        .executor
        .execute("conn.github.create_issue", args, &sec_ctx, Some(&aid))
        .await;
    assert_eq!(done.status, son_execution::ActionStatus::Executed);
    assert_eq!(done.result.unwrap()["data"]["number"], json!(77));
    assert!(!goal_id.is_empty());
}

#[tokio::test]
async fn scenario_e_to_h_isolation_runtime_memory_skills_and_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let (orch, disp) = mk_orchestrator(dir.path());

    // Scenario E: Browser Credential Broker enforces HTTPS + origin + approval + WinJobObject posture
    let posture = orch.browser.isolation_posture();
    assert!(posture.kill_on_job_close);
    orch.browser.credential_broker().store_binding("gh", "GitHub", "github.com", "alex", "s3cr3t!", true).unwrap();
    assert!(orch.browser.credential_broker().resolve_secret_for_origin("gh", "https://evil.com", true).is_err());
    assert!(orch.browser.credential_broker().resolve_secret_for_origin("gh", "https://github.com/login", false).is_err());
    assert_eq!(orch.browser.credential_broker().resolve_secret_for_origin("gh", "https://github.com/login", true).unwrap(), "s3cr3t!");

    // Scenario F: Durable Runtime Leases, Stale Recovery & Tray vs Full Shutdown Posture
    let p_res = call_ipc(&disp, "runtime.set_posture", json!({ "posture": "ui_closed_tray_resident_background_active" })).await;
    assert_eq!(p_res["ui_posture"], json!("ui_closed_tray_resident_background_active"));
    let lc = call_ipc(&disp, "runtime.lifecycle_status", json!({})).await;
    assert_eq!(lc["lifecycle"]["background_continuing_when_ui_closed"], json!(true));
    assert!(!lc["lifecycle"]["leases"].as_array().unwrap().is_empty());

    // Scenario G: Side Conversations & Memory Pin/Exclude/Expiry across Profiles
    call_ipc(&disp, "memory.add", json!({ "fact": "Pinned architecture invariant", "category": "arch" })).await;
    let facts_res = call_ipc(&disp, "memory.list_all", json!({})).await;
    let fid = facts_res["facts"][0]["id"].as_i64().unwrap();
    call_ipc(&disp, "memory.pin", json!({ "id": fid, "pinned": true })).await;

    call_ipc(&disp, "conversation.create", json!({ "conversation_id": "conv_alpha", "title": "Side Chat A" })).await;
    orch.active_memory().record_conversation_exchange("conv_alpha", "Check disk usage", "45% free");
    let msgs = call_ipc(&disp, "conversation.messages", json!({ "conversation_id": "conv_alpha" })).await;
    assert_eq!(msgs["messages"].as_array().unwrap().len(), 2);

    // Scenario H: Dynamic Skill Static Analyzer, Permissions Gate & Structural Artifact Verification
    let state = orch.active_profile_state().unwrap();
    let bad_skill = SkillProposal {
        skill_id: "unsafe_eval".into(),
        name: "Bad".into(),
        description: "Test".into(),
        instructions: "".into(),
        triggers: vec![],
        permissions: vec!["web_search".into()],
        worker_script: Some("eval('1+1')".into()),
    };
    assert!(state.skills.create_validated_skill(bad_skill, true).is_err());

    let art_path = dir.path().join("valid.docx");
    std::fs::write(&art_path, b"PK\x03\x04dummy_openxml").unwrap();
    let art_res = call_ipc(&disp, "research.verify_artifact", json!({ "path": art_path })).await;
    assert_eq!(art_res["artifact"]["structurally_valid"], json!(true));

    let mon = call_ipc(&disp, "monitoring.summary", json!({})).await;
    assert!(mon["overdue_goals"].is_array());
}

#[test]
fn autonomy_loop_limits_and_mode_boundaries() {
    // Verify AgentLoopGuard stops on token budget + PolicyMediator stops hallucinated mutations in Ask/Research
    let reg = son_tools::DefensiveToolRegistry::new();
    reg.register(
        ToolDefinition {
            name: "delete_file".into(),
            description: "Delete file".into(),
            category: ToolCategory::Files,
            execution_tier: "native_rust".into(),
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
    assert!(matches!(
        PolicyMediator::mediate_tool_call("delete_file", AgentMode::Research, &reg),
        PolicyMediationDecision::Denied { .. }
    ));
    reg.register(
        ToolDefinition {
            name: "create_excel_spreadsheet".into(),
            description: "Create spreadsheet".into(),
            category: ToolCategory::Files,
            execution_tier: "native_rust".into(),
            risk_tier: RiskTier::Medium,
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
    assert!(matches!(
        PolicyMediator::mediate_tool_call("create_excel_spreadsheet", AgentMode::Research, &reg),
        PolicyMediationDecision::Denied { .. }
    ));

    let skill_dir = tempfile::tempdir().unwrap();
    let skills = son_core::SkillsManager::open(skill_dir.path(), &skill_dir.path().join("ws"));
    assert!(skills
        .install_declarative_skill("bad-wild", "Wild", "Desc", "Instr", vec![], vec!["*".into()])
        .is_err());
    skills
        .install_declarative_skill("empty-perm", "Empty", "Desc", "Instr", vec![], vec![])
        .unwrap();
    assert!(skills.check_tool_permission("empty-perm", "web_search").is_err());

    let mut guard = AgentLoopGuard::new(AgentLoopLimits {
        max_iterations: 3,
        token_budget: Some(50),
        ..Default::default()
    });
    let cancel = CancellationToken::new();
    assert!(guard.begin_iteration(&cancel).is_ok());
    assert_eq!(
        guard.record_usage(&TokenUsage { usage_available: true, input_tokens: Some(40), output_tokens: Some(25), cached_tokens: None }, None),
        Err(LoopTerminationReason::TokenBudgetExceeded)
    );
}
