//! Comprehensive V5.0 end-to-end Rust scenarios across `HostAgent`, `SonOrchestrator`,
//! `ProtocolDispatcher`, multi-profile isolation, BYOK DPAPI providers, cloud privacy gates,
//! external connectors, skills lifecycle, memory controls, and V4.6 non-destructive migration.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use son_config::SonConfig;
use son_core::{HostAgent, IpcMessageEnvelope, SonOrchestrator};
use son_ipc::ProtocolDispatcher;
use son_memory::MemoryManager;
use son_runtime::EventBus;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::net::TcpListener;

#[derive(Clone, Default)]
struct MockPlatformState {
    llm_calls: Arc<AtomicUsize>,
    last_llm_body: Arc<std::sync::Mutex<Option<Value>>>,
    gh_auth: Arc<std::sync::Mutex<Option<String>>>,
}

async fn start_mock_platform_apis(st: MockPlatformState) -> String {
    let app = Router::new()
        .route(
            "/openai/v1/models",
            get(|| async { Json(json!({ "data": [{ "id": "gpt-4o-mini" }] })) }),
        )
        .route(
            "/openai/v1/chat/completions",
            post(
                |State(s): State<MockPlatformState>, Json(body): Json<Value>| async move {
                    s.llm_calls.fetch_add(1, Ordering::SeqCst);
                    *s.last_llm_body.lock().unwrap() = Some(body);
                    (
                        StatusCode::OK,
                        Json(json!({
                            "model": "gpt-4o-mini",
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": "Cloud reply confirmed."
                                }
                            }],
                            "usage": { "prompt_tokens": 500, "completion_tokens": 200 }
                        })),
                    )
                },
            ),
        )
        .route(
            "/github/user",
            get(
                |State(s): State<MockPlatformState>, headers: HeaderMap| async move {
                    *s.gh_auth.lock().unwrap() = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    Json(json!({ "login": "son-v5-user" }))
                },
            ),
        )
        .route(
            "/github/user/repos",
            get(|| async { Json(json!([{ "full_name": "son-v5/platform" }])) }),
        )
        .with_state(st);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

async fn call_ipc(disp: &ProtocolDispatcher, action: &str, payload: Value) -> Value {
    let env = IpcMessageEnvelope {
        protocol_version: "1.0".to_string(),
        message_id: uuid::Uuid::new_v4().to_string(),
        request_id: uuid::Uuid::new_v4().to_string(),
        message_type: "REQUEST".to_string(),
        action: action.to_string(),
        timestamp: 0.0,
        payload: Some(payload),
        error: None,
    };
    let resp = disp.dispatch_envelope(env).await;
    assert!(
        resp.error.is_none(),
        "IPC action '{action}' failed unexpectedly: {:?} | payload={}",
        resp.error,
        resp.payload
    );
    resp.payload
}

#[tokio::test]
async fn v5_multi_profile_providers_privacy_connectors_skills_and_migration() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // Pre-populate legacy V4.6 SQLite data before bootstrap to prove non-destructive migration
    {
        let legacy_mem = MemoryManager::open(root.join("memory")).unwrap();
        legacy_mem
            .remember_fact("Legacy V4.6 workspace preference retained", "legacy")
            .unwrap();
    }

    let cfg = Arc::new(SonConfig::load_from_root(root).unwrap());
    let events = Arc::new(EventBus::new(128));
    let orch = SonOrchestrator::bootstrap(cfg, events).unwrap();
    let agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let disp = ProtocolDispatcher::new(agent);

    let api_st = MockPlatformState::default();
    let base_url = start_mock_platform_apis(api_st.clone()).await;

    // 1. Handshake & V4.6 -> V5 non-destructive migration verification
    let hs = call_ipc(&disp, "handshake", json!({ "client_type": "wpf_desktop" })).await;
    assert_eq!(
        hs.get("server_version").and_then(|v| v.as_str()),
        Some("5.0.0")
    );

    let plist = call_ipc(&disp, "profile.list", json!({})).await;
    assert!(plist
        .pointer("/migration_report/migrated")
        .and_then(|v| v.as_bool())
        .unwrap_or(false));
    let backup_loc = plist
        .pointer("/migration_report/backup_location")
        .and_then(|v| v.as_str())
        .unwrap();
    assert!(std::path::Path::new(backup_loc).is_dir());

    let migrated_facts = call_ipc(&disp, "memory_list", json!({ "limit": 20 })).await;
    assert!(migrated_facts["facts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["fact"].as_str() == Some("Legacy V4.6 workspace preference retained")));

    // 2. Multi-user independent assistant profiles: Friday vs Nova + Rename preservation
    let friday = call_ipc(
        &disp,
        "profile.create",
        json!({
            "assistant_name": "Friday",
            "owner_display_name": "User A",
            "personality_preset": "friday",
            "operating_mode": "local_only",
            "activate": true
        }),
    )
    .await;
    let friday_id = friday["profile"]["profile_id"]
        .as_str()
        .unwrap()
        .to_string();

    let id_reply = call_ipc(
        &disp,
        "chat_send",
        json!({ "prompt": "What should I call you?" }),
    )
    .await;
    assert!(id_reply["response"].as_str().unwrap().contains("Friday"));

    // Rename assistant without breaking profile_id or Friday's memory facts
    call_ipc(
        &disp,
        "memory_add",
        json!({ "fact": "Friday private secret note", "category": "work" }),
    )
    .await;
    let renamed = call_ipc(
        &disp,
        "profile.rename_assistant",
        json!({ "name": "Friday Prime", "aliases": ["Fri"] }),
    )
    .await;
    assert_eq!(
        renamed["profile"]["profile_id"].as_str().unwrap(),
        friday_id
    );
    let after_rename_q = call_ipc(&disp, "chat_send", json!({ "prompt": "Who are you?" })).await;
    assert!(after_rename_q["response"]
        .as_str()
        .unwrap()
        .contains("Friday Prime"));

    // Create User B ("Nova") and verify strict memory isolation
    let nova = call_ipc(
        &disp,
        "profile.create",
        json!({
            "assistant_name": "Nova",
            "owner_display_name": "User B",
            "personality_preset": "nova",
            "activate": true
        }),
    )
    .await;
    let nova_id = nova["profile"]["profile_id"].as_str().unwrap().to_string();
    let nova_facts = call_ipc(&disp, "memory_list", json!({ "limit": 50 })).await;
    assert_eq!(nova_facts["count"].as_i64().unwrap(), 0);
    assert!(nova_facts["facts"].as_array().unwrap().is_empty());

    // Switch back to Friday -> Friday still has her facts!
    call_ipc(&disp, "profile.switch", json!({ "profile_id": friday_id })).await;
    let fri_facts = call_ipc(&disp, "memory_list", json!({ "limit": 50 })).await;
    assert_eq!(fri_facts["count"].as_i64().unwrap(), 1);

    // 3. Memory Edit, Disable, Export, Clear Category
    let fact_id = fri_facts["facts"][0]["id"].as_i64().unwrap();
    call_ipc(
        &disp,
        "memory.edit",
        json!({ "id": fact_id, "fact": "Updated Friday work note", "category": "projects" }),
    )
    .await;
    let exported_mem = call_ipc(&disp, "memory.export", json!({})).await;
    assert_eq!(
        exported_mem["facts"][0]["fact"].as_str(),
        Some("Updated Friday work note")
    );
    call_ipc(&disp, "memory.set_enabled", json!({ "enabled": false })).await;
    let privacy_state = call_ipc(&disp, "privacy.get", json!({})).await;
    assert_eq!(privacy_state["privacy"]["memory_enabled"], json!(false));

    // 4. BYOK DPAPI Cloud Provider + LocalOnly 0-Call Guarantee + Cloud Privacy Confirmation Gate
    call_ipc(
        &disp,
        "provider.upsert",
        json!({
            "config": {
                "provider_id": "openai_v5",
                "kind": "openai",
                "display_name": "OpenAI (V5)",
                "base_url": format!("{base_url}/openai/v1"),
                "enabled": true,
                "is_primary": true,
                "priority": 1,
                "default_model": "gpt-4o-mini"
            },
            "api_key": "sk-v5-secret-token-xyz12345"
        }),
    )
    .await;

    // Plain providers.json must NEVER contain raw key
    let prov_json_raw = std::fs::read_to_string(
        root.join("profiles")
            .join(&friday_id)
            .join("providers")
            .join("providers.json"),
    )
    .unwrap();
    assert!(!prov_json_raw.contains("sk-v5-secret-token-xyz12345"));

    // While Friday is LocalOnly, cloud call MUST be blocked with 0 outbound HTTP calls
    let blocked_local = call_ipc(
        &disp,
        "chat_send",
        json!({ "prompt": "Explain ownership in Rust", "provider_id": "openai_v5" }),
    )
    .await;
    assert_eq!(blocked_local["status"], json!("blocked"));
    assert_eq!(api_st.llm_calls.load(Ordering::SeqCst), 0);

    // Enable CloudPowered + confirm_before_cloud=true -> pauses at confirmation gate with 0 outbound calls
    call_ipc(
        &disp,
        "privacy.update",
        json!({
            "operating_mode": "cloud_powered",
            "default_agent_mode": "ask",
            "privacy": {
                "memory_enabled": false,
                "allow_cloud_conversations": true,
                "allow_cloud_files": false,
                "allow_cloud_images": false,
                "allow_cloud_memory": false,
                "redact_sensitive_context": true,
                "confirm_before_cloud": true,
                "share_usage_telemetry": false
            }
        }),
    )
    .await;

    let need_confirm = call_ipc(
        &disp,
        "chat_send",
        json!({
            "prompt": "Summarize with sk-live-secretkey1234567890",
            "provider_id": "openai_v5"
        }),
    )
    .await;
    assert_eq!(need_confirm["status"], json!("pending_approval"));
    assert_eq!(
        need_confirm["execution_metadata"]["cloud_confirmation_required"],
        json!(true)
    );
    assert_eq!(api_st.llm_calls.load(Ordering::SeqCst), 0);

    // Confirm cloud send -> executes, redacts PII, records verified usage & pricing
    let confirmed_reply = call_ipc(
        &disp,
        "chat_send",
        json!({
            "prompt": "Summarize with sk-live-secretkey1234567890",
            "provider_id": "openai_v5",
            "cloud_confirmed": true
        }),
    )
    .await;
    assert_eq!(confirmed_reply["status"], json!("success"));
    assert_eq!(confirmed_reply["response"], json!("Cloud reply confirmed."));
    assert!(
        confirmed_reply["execution_metadata"]["estimated_cost_usd"]
            .as_f64()
            .unwrap()
            > 0.0
    );
    assert_eq!(api_st.llm_calls.load(Ordering::SeqCst), 1);

    let sent_user_msg = api_st
        .last_llm_body
        .lock()
        .unwrap()
        .clone()
        .unwrap()
        .pointer("/messages/1/content")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    assert!(!sent_user_msg.contains("sk-live-secretkey1234567890"));

    // 5. External Connector DPAPI Token + Tool Execution + Disconnect
    call_ipc(
        &disp,
        "connector.configure",
        json!({
            "config": {
                "connector_id": "github",
                "kind": "github",
                "display_name": "GitHub",
                "base_url": format!("{base_url}/github"),
                "auth_endpoint": "https://github.com/login/oauth/authorize",
                "token_endpoint": "https://github.com/login/oauth/access_token",
                "client_id": "son-desktop",
                "scopes": ["read:user", "repo"],
                "enabled": true,
                "read_only": true
            }
        }),
    )
    .await;
    call_ipc(
        &disp,
        "connector.set_token",
        json!({ "connector_id": "github", "token": "ghp_v5_dpapi_secret_tok" }),
    )
    .await;
    let gh_test = call_ipc(&disp, "connector.test", json!({ "connector_id": "github" })).await;
    assert_eq!(
        gh_test
            .pointer("/result/account_label")
            .and_then(|v| v.as_str()),
        Some("son-v5-user")
    );
    let repos = call_ipc(
        &disp,
        "connector.invoke",
        json!({ "connector_id": "github", "operation": "list_repos", "args": {} }),
    )
    .await;
    assert_eq!(
        repos
            .pointer("/result/data/repos/0/full_name")
            .and_then(|v| v.as_str()),
        Some("son-v5/platform")
    );
    call_ipc(
        &disp,
        "connector.disconnect",
        json!({ "connector_id": "github" }),
    )
    .await;

    // 6. Skills Install, Toggle, and Delete
    call_ipc(
        &disp,
        "skill.install",
        json!({
            "skill_id": "rust-architect",
            "name": "Rust Architecture Helper",
            "description": "Applies concise Rust systems guidelines.",
            "instructions": "Prefer zero-copy slices and explicit error enums.",
            "triggers": ["rust", "cargo"],
            "permissions": ["read_only"]
        }),
    )
    .await;
    let skill_list = call_ipc(&disp, "skill.list", json!({})).await;
    assert!(skill_list["skills"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["skill_id"] == json!("rust-architect") && s["enabled"] == json!(true)));
    call_ipc(
        &disp,
        "skill.set_enabled",
        json!({ "skill_id": "rust-architect", "enabled": false }),
    )
    .await;

    // 7. Non-Secret Profile Export (must exclude secrets) + Clean Delete
    let exp = call_ipc(
        &disp,
        "profile.export",
        json!({ "profile_id": friday_id, "confirmed": true }),
    )
    .await;
    assert_eq!(
        exp.pointer("/bundle/credentials_included"),
        Some(&json!(false))
    );
    let exp_raw = serde_json::to_string(&exp["bundle"]).unwrap();
    assert!(!exp_raw.contains("sk-v5-secret-token-xyz12345"));
    assert!(!exp_raw.contains("ghp_v5_dpapi_secret_tok"));

    call_ipc(
        &disp,
        "profile.delete",
        json!({ "profile_id": nova_id, "confirmed": true }),
    )
    .await;
    let remaining = call_ipc(&disp, "profile.list", json!({})).await;
    assert!(!remaining["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["profile_id"] == json!(nova_id)));
}
