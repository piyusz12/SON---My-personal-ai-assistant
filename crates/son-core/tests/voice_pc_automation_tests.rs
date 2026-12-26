#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::json;
use son_config::SonConfig;
use son_core::intent_router::{IntentRouter, IntentType};
use son_core::orchestrator::build_context_for_request;
use son_core::{InterfaceRequest, SonOrchestrator};
use son_execution::{ExecutionContext, ExecutionStatus};
use son_profiles::{AssistantIdentity, CommunicationStyle, PersonalityProfile, PromptBuilder};
use son_runtime::EventBus;
use son_security::policy::{classify_risk, RiskTier};
use std::sync::Arc;

#[tokio::test]
async fn trilingual_intent_routing_pc_tools_power_gating_and_routine_scheduling() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
    let events = Arc::new(EventBus::new(32));
    let orch = SonOrchestrator::bootstrap(cfg, events).unwrap();
    let reg = &orch.registry;

    // 1. Verify expanded Whole-PC & Automation tool suite registered properly
    for expected_tool in [
        "restore_window",
        "activate_window",
        "discover_installed_apps",
        "get_volume",
        "set_mute",
        "adjust_volume",
        "media_control",
        "set_brightness",
        "lock_pc",
        "power_control",
        "send_hotkey",
        "click_screen",
        "scroll_screen",
        "schedule_routine",
        "pause_routine",
        "resume_routine",
        "speak_text",
    ] {
        assert!(
            reg.get_definition(expected_tool).is_some(),
            "Expected registered tool '{expected_tool}'"
        );
    }

    // 2. Verify high-risk power transitions require explicit HITL approval and cannot run in routines
    let pwr_def = reg.get_definition("power_control").unwrap();
    assert!(pwr_def.requires_approval);
    assert_eq!(
        classify_risk(
            "power_control",
            &json!({ "action": "shutdown" }),
            Some(pwr_def.risk_tier)
        ),
        RiskTier::High
    );

    let pwr_req = InterfaceRequest::new("usr_primary", "desktop", "restart pc").unwrap();
    let sec_ctx = build_context_for_request(&orch, &pwr_req).unwrap();
    let exec_ctx = ExecutionContext {
        security: sec_ctx,
        approval_id: None,
        allow_visual_fallback: false,
    };
    let pwr_res = orch
        .router
        .route("power_control", json!({ "action": "restart" }), &exec_ctx)
        .await;
    assert_eq!(pwr_res.status, ExecutionStatus::PendingApproval);

    // Attempting to include power_control inside schedule_routine must be rejected by AutomationEngine security
    let bad_routine = reg
        .dispatch(
            "schedule_routine",
            json!({
                "name": "bad_shutdown_job",
                "objective": "shutdown pc daily",
                "schedule_type": "daily",
                "daily_hour": 23,
                "daily_minute": 0,
                "allowed_tools": "power_control"
            }),
        )
        .await;
    assert!(bad_routine.is_err());

    // 3. Valid natural-language-style schedule_routine -> pause_routine -> resume_routine end-to-end
    let created = reg
        .dispatch(
            "schedule_routine",
            json!({
                "name": "morning_system_pulse",
                "objective": "Check CPU, GPU, and volume health every morning",
                "schedule_type": "daily",
                "daily_hour": 9,
                "daily_minute": 30
            }),
        )
        .await
        .expect("schedule_routine should create persisted routine");
    let rid = created["routine_id"].as_str().unwrap().to_string();
    assert_eq!(created["created"], true);

    let paused = reg
        .dispatch("pause_routine", json!({ "routine_id": rid }))
        .await
        .unwrap();
    assert_eq!(paused["state"], "Paused");

    let resumed = reg
        .dispatch("resume_routine", json!({ "routine_id": rid }))
        .await
        .unwrap();
    assert_eq!(resumed["state"], "WaitingForTrigger");

    // 4. Discover installed Windows apps & verify discover_installed_apps executes cleanly
    let apps = reg
        .dispatch("discover_installed_apps", json!({ "query": "notepad" }))
        .await
        .unwrap();
    assert!(apps["count"].as_u64().unwrap_or(0) >= 1);

    // 5. Trilingual IntentRouter & PromptBuilder verification
    let cls_hi = IntentRouter::classify("मेरा सिस्टम चेक करने का रूटीन बनाओ");
    assert_eq!(cls_hi.intent, IntentType::Complex);
    assert!(cls_hi.needs_tools);

    let cls_hinglish = IntentRouter::classify("awaz kam karo aur gaana play karo");
    assert_eq!(cls_hinglish.intent, IntentType::Complex);
    assert!(cls_hinglish.needs_tools);

    let id = AssistantIdentity {
        name: "Friday".to_string(),
        ..Default::default()
    };
    assert!(PromptBuilder::answer_identity_query(&id, "tumhara naam kya hai")
        .unwrap()
        .contains("Friday"));
    assert!(PromptBuilder::answer_identity_query(&id, "आपका नाम क्या है?")
        .unwrap()
        .contains("Friday"));

    let sys_prompt = PromptBuilder::build_system_prompt(
        "POLICY",
        "Owner",
        &id,
        &PersonalityProfile::default(),
        &CommunicationStyle::default(),
        None,
    );
    assert!(sys_prompt.contains("MULTILINGUAL & VOICE CONVERSATIONAL FLUENCY"));
}
