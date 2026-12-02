#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::{json, Value};
use son_automation::{DesktopAutomationStore, RoutineManager, RoutineStep};
use son_config::SonConfig;
use son_core::{HostAgent, IpcMessageEnvelope, OrchestrationStatus, SonOrchestrator};
use son_ipc::ProtocolDispatcher;
use son_runtime::EventBus;
use std::sync::Arc;

fn msg(action: &str, payload: Option<Value>) -> IpcMessageEnvelope {
    serde_json::from_value(json!({
        "action": action,
        "payload": payload,
    }))
    .unwrap()
}

#[tokio::test]
async fn end_to_end_ipc_host_agent_automations_and_routines() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
    let events = Arc::new(EventBus::new(64));
    let orch = SonOrchestrator::bootstrap(cfg, events).unwrap();
    let agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let disp = ProtocolDispatcher::new(Arc::clone(&agent));

    // 1. Ping
    let ping = disp.dispatch_envelope(msg("ping", None)).await;
    assert_eq!(ping.payload["status"], "PONG");
    assert_eq!(ping.payload["engine"], "rust");

    // 2. Chat send (fast-path list windows)
    let chat = disp
        .dispatch_envelope(msg(
            "chat_send",
            Some(json!({ "prompt": "list open windows", "user_id": "Dad" })),
        ))
        .await;
    assert_eq!(
        chat.payload["status"],
        serde_json::to_value(OrchestrationStatus::Success).unwrap()
    );

    // 3. Hardware telemetry
    let hw = disp
        .dispatch_envelope(msg("hardware_telemetry", None))
        .await;
    assert_eq!(hw.payload["status"], "SUCCESS");
    assert!(hw.payload["ram_total_bytes"].as_u64().unwrap_or(0) > 0);

    // 4. Model switch over IPC
    let sw = disp
        .dispatch_envelope(msg(
            "model_set",
            Some(json!({ "model": "qwen2.5-coder:7b" })),
        ))
        .await;
    assert_eq!(sw.payload["active_model"], "qwen2.5-coder:7b");

    // 5. Desktop automation CRUD + safe execution via IPC
    let created = disp
        .dispatch_envelope(msg(
            "automation_create",
            Some(json!({
                "name": "Repo Check",
                "description": "Git check",
                "trigger": "Manual",
                "command": "git status"
            })),
        ))
        .await;
    assert_eq!(created.payload["status"], "SUCCESS");
    let item_id = created.payload["automation"]["Id"]
        .as_str()
        .unwrap()
        .to_string();

    let toggled = disp
        .dispatch_envelope(msg("automation_toggle", Some(json!({ "id": item_id }))))
        .await;
    assert_eq!(toggled.payload["automation"]["IsActive"], false);

    // 6. Verify persisted automation reload + routine persistence cleanly on disk
    let store = DesktopAutomationStore::load(dir.path().join("data/automations.json"));
    assert_eq!(store.list().len(), 1);
    assert_eq!(store.list()[0].name, "Repo Check");
    let rm = RoutineManager::load(dir.path().join("config/routines.json"));
    rm.upsert(
        "sys_check",
        "Quick hardware check",
        vec![RoutineStep {
            tool: "get_system_info".to_string(),
            args: json!({}),
        }],
    )
    .unwrap();
    assert!(rm.list().contains_key("sys_check"));
}
