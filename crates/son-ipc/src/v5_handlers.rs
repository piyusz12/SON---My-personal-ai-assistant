//! IPC sub-dispatcher for SON V5.0 personal assistant platform domains:
//! `profile.*`, `onboarding.*`, `privacy.*`, `provider.*`, `usage.*`,
//! `connector.*`, `skill.*`, and `memory.*` edit/clear/export controls.

use serde_json::{json, Value};
use son_connectors::ConnectorConfig;
use son_core::SonOrchestrator;
use son_profiles::{
    AgentMode, AssistantIdentity, CommunicationStyle, OperatingMode, PersonalityPreset,
    PersonalityProfile, PrivacySettings, ProfileRecord, VoicePreferences,
};
use son_providers::{
    ProviderConfig, ProviderKind, TaskRole, UnifiedChatMessage, UnifiedChatRequest,
    PRICING_CATALOG_UPDATED_AT,
};
use son_security::audit::AuditEventInput;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Routes `profile.*`, `onboarding.*`, `privacy.*`, `provider.*`, `usage.*`,
/// `connector.*`, `skill.*`, and `memory.*` IPC requests to `orch`.
pub async fn dispatch_v5_action(
    orch: &Arc<SonOrchestrator>,
    action: &str,
    payload: &Value,
    request_id: &str,
) -> Result<Value, String> {
    match action {
        // -------------------------------------------------------------------
        // Profiles & Identity
        // -------------------------------------------------------------------
        "profile.list" => {
            let summaries = orch.v5.profiles.list_summaries();
            let active = orch.v5.profiles.active_profile();
            let migration = orch.v5.profiles.migration_report().clone();
            Ok(json!({
                "status": "SUCCESS",
                "active_profile_id": active.profile_id,
                "active_profile": active,
                "profiles": summaries,
                "migration_report": migration,
            }))
        }

        "profile.get_active" => {
            let active = orch.v5.profiles.active_profile();
            let migration = orch.v5.profiles.migration_report().clone();
            Ok(json!({
                "status": "SUCCESS",
                "profile": active,
                "migration_report": migration,
            }))
        }

        "profile.create" => {
            let assistant_name = payload
                .get("assistant_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "assistant_name is required.".to_string())?;
            let owner_name = payload
                .get("owner_display_name")
                .and_then(|v| v.as_str())
                .unwrap_or("User");
            let preset = payload
                .get("personality_preset")
                .and_then(|v| v.as_str())
                .and_then(parse_preset)
                .unwrap_or(PersonalityPreset::Custom);
            let op_mode = payload
                .get("operating_mode")
                .and_then(|v| v.as_str())
                .and_then(OperatingMode::parse)
                .unwrap_or(OperatingMode::LocalOnly);

            let rec = orch
                .v5
                .profiles
                .create_profile(assistant_name, owner_name, preset, op_mode)
                .map_err(|e| e.to_string())?;
            let switch = payload
                .get("activate")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if switch {
                let _ = orch
                    .v5
                    .switch_active_profile(&rec.profile_id, &orch.registry)?;
            }
            audit_v5(orch, "V5_PROFILE_CREATED", &rec.profile_id, request_id);
            Ok(json!({ "status": "SUCCESS", "profile": rec }))
        }

        "profile.switch" => {
            let pid = payload
                .get("profile_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "profile_id is required.".to_string())?;
            let _state = orch.v5.switch_active_profile(pid, &orch.registry)?;
            let rec = orch.v5.profiles.active_profile();
            audit_v5(orch, "V5_PROFILE_SWITCHED", pid, request_id);
            Ok(json!({ "status": "SUCCESS", "profile": rec }))
        }

        "profile.rename_assistant" => {
            let pid = target_profile_id(orch, payload);
            let name = payload
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "name is required.".to_string())?;
            let aliases = payload
                .get("aliases")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect::<Vec<_>>()
                });
            let rec = orch
                .v5
                .profiles
                .rename_assistant(&pid, name, aliases)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_ASSISTANT_RENAMED", &pid, request_id);
            Ok(json!({ "status": "SUCCESS", "profile": rec }))
        }

        "profile.update" => {
            let pid = target_profile_id(orch, payload);
            let mut rec = orch
                .v5
                .profiles
                .get_profile(&pid)
                .map_err(|e| e.to_string())?;
            apply_profile_patch(&mut rec, payload)?;
            let updated = orch
                .v5
                .profiles
                .update_profile(rec)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_PROFILE_UPDATED", &pid, request_id);
            Ok(json!({ "status": "SUCCESS", "profile": updated }))
        }

        "profile.set_modes" => {
            let pid = target_profile_id(orch, payload);
            let op_mode = payload
                .get("operating_mode")
                .and_then(|v| v.as_str())
                .and_then(OperatingMode::parse);
            let agent_mode = payload
                .get("default_agent_mode")
                .and_then(|v| v.as_str())
                .and_then(AgentMode::parse);
            let privacy = payload
                .get("privacy")
                .and_then(|v| serde_json::from_value::<PrivacySettings>(v.clone()).ok());
            let rec = orch
                .v5
                .profiles
                .set_modes(&pid, op_mode, agent_mode, privacy)
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "profile": rec }))
        }

        "profile.export" => {
            let pid = target_profile_id(orch, payload);
            let confirmed = payload
                .get("confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let layout = orch
                .v5
                .profiles
                .layout_for(&pid)
                .map_err(|e| e.to_string())?;
            let dest = payload
                .get("destination_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| layout.exports_dir.join(format!("{pid}_export.json")));

            let state = orch.v5.state_for_profile(&pid, &orch.registry)?;
            let facts: Vec<Value> = state
                .memory
                .structured
                .get_facts(None, 500)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|f| serde_json::to_value(f).ok())
                .collect();

            let bundle = orch
                .v5
                .profiles
                .export_profile(&pid, &dest, facts, Vec::new(), confirmed)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_PROFILE_EXPORTED", &pid, request_id);
            Ok(json!({
                "status": "SUCCESS",
                "export_path": dest.to_string_lossy(),
                "bundle": bundle,
            }))
        }

        "profile.import" => {
            let src = payload
                .get("source_path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "source_path is required.".to_string())?;
            let rec = orch
                .v5
                .profiles
                .import_profile(std::path::Path::new(src))
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_PROFILE_IMPORTED", &rec.profile_id, request_id);
            Ok(json!({ "status": "SUCCESS", "profile": rec }))
        }

        "profile.delete" => {
            let pid = payload
                .get("profile_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "profile_id is required.".to_string())?;
            let confirmed = payload
                .get("confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            orch.v5.release_profile_handles(pid);
            orch.v5
                .profiles
                .delete_profile(pid, confirmed)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_PROFILE_DELETED", pid, request_id);
            Ok(json!({
                "status": "SUCCESS",
                "deleted_profile_id": pid,
                "active_profile": orch.v5.profiles.active_profile(),
            }))
        }

        // -------------------------------------------------------------------
        // Onboarding Wizard
        // -------------------------------------------------------------------
        "onboarding.get" => {
            let active = orch.v5.profiles.active_profile();
            Ok(json!({
                "status": "SUCCESS",
                "profile_id": active.profile_id,
                "onboarding": active.onboarding,
                "profile": active,
            }))
        }

        "onboarding.update" => {
            let pid = target_profile_id(orch, payload);
            let mut rec = orch
                .v5
                .profiles
                .get_profile(&pid)
                .map_err(|e| e.to_string())?;
            apply_profile_patch(&mut rec, payload)?;
            if let Some(done) = payload.get("completed").and_then(|v| v.as_bool()) {
                rec.onboarding.completed = done;
            }
            if let Some(skipped) = payload.get("skipped").and_then(|v| v.as_bool()) {
                rec.onboarding.skipped = skipped;
            }
            if let Some(step) = payload.get("current_step").and_then(|v| v.as_u64()) {
                rec.onboarding.current_step = (step as u8).clamp(1, 8);
            }
            if let Some(steps) = payload.get("completed_steps").and_then(|v| v.as_array()) {
                rec.onboarding.completed_steps = steps
                    .iter()
                    .filter_map(|x| x.as_u64().map(|n| n as u8))
                    .collect();
            }

            // Optional onboarding quick provider setup + API key into DPAPI vault
            if let Some(prov_id) = payload
                .get("provider_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                let state = orch.v5.state_for_profile(&pid, &orch.registry)?;
                if let Some(cfg_val) = payload.get("provider_config") {
                    if let Ok(cfg) = serde_json::from_value::<ProviderConfig>(cfg_val.clone()) {
                        let key = payload.get("provider_api_key").and_then(|v| v.as_str());
                        state
                            .providers
                            .upsert_provider(cfg, key)
                            .map_err(|e| e.to_string())?;
                    }
                } else {
                    if let Some(key) = payload
                        .get("provider_api_key")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        state
                            .providers
                            .set_provider_api_key(prov_id, key)
                            .map_err(|e| e.to_string())?;
                    }
                    let _ = state.providers.set_active_provider(prov_id);
                }
            }

            let updated = orch
                .v5
                .profiles
                .update_profile(rec)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_ONBOARDING_UPDATED", &pid, request_id);
            Ok(json!({ "status": "SUCCESS", "profile": updated }))
        }

        // -------------------------------------------------------------------
        // Privacy & Cloud Consent
        // -------------------------------------------------------------------
        "privacy.get" => {
            let active = orch.v5.profiles.active_profile();
            let vault_keys = orch
                .v5
                .profiles
                .vault_for(&active.profile_id)
                .ok()
                .and_then(|v| v.list_keys().ok())
                .unwrap_or_default();
            Ok(json!({
                "status": "SUCCESS",
                "profile_id": active.profile_id,
                "operating_mode": active.operating_mode,
                "default_agent_mode": active.default_agent_mode,
                "privacy": active.privacy,
                "dpapi_secret_keys": vault_keys,
            }))
        }

        "privacy.update" => {
            let pid = target_profile_id(orch, payload);
            let op_mode = payload
                .get("operating_mode")
                .and_then(|v| v.as_str())
                .and_then(OperatingMode::parse);
            let agent_mode = payload
                .get("default_agent_mode")
                .and_then(|v| v.as_str())
                .and_then(AgentMode::parse);
            let privacy = payload
                .get("privacy")
                .and_then(|v| serde_json::from_value::<PrivacySettings>(v.clone()).ok())
                .or_else(|| serde_json::from_value::<PrivacySettings>(payload.clone()).ok());
            let updated = orch
                .v5
                .profiles
                .set_modes(&pid, op_mode, agent_mode, privacy)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_PRIVACY_UPDATED", &pid, request_id);
            Ok(json!({ "status": "SUCCESS", "profile": updated }))
        }

        "privacy.preview_cloud" => {
            let active = orch.v5.profiles.active_profile();
            let state = orch
                .v5
                .state_for_profile(&active.profile_id, &orch.registry)?;
            let prov_id = payload
                .get("provider_id")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| state.providers.active_provider_id());
            let cfg = state
                .providers
                .get_provider_config(&prov_id)
                .ok_or_else(|| format!("Provider '{prov_id}' not found."))?;
            let model = payload
                .get("model")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&cfg.default_model);
            let req = UnifiedChatRequest {
                task_role: TaskRole::DefaultChat,
                model: model.to_string(),
                messages: vec![UnifiedChatMessage {
                    role: "user".to_string(),
                    content: String::new(),
                    images_base64: Vec::new(),
                    tool_call_id: None,
                    tool_calls: Vec::new(),
                }],
                tools: Vec::new(),
                structured_schema: None,
                temperature: None,
                max_tokens: None,
                has_file_attachments: payload
                    .get("has_file_attachments")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                has_image_attachments: payload
                    .get("has_image_attachments")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                uses_profile_memory: payload
                    .get("uses_profile_memory")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(active.privacy.memory_enabled),
                cloud_confirmed: false,
            };
            let preview = state
                .providers
                .build_privacy_preview(&cfg, model, &req, &active.privacy);
            Ok(json!({ "status": "SUCCESS", "preview": preview }))
        }

        // -------------------------------------------------------------------
        // Multi-Provider AI & Usage Accounting
        // -------------------------------------------------------------------
        "provider.list" => {
            let state = orch.active_profile_state()?;
            Ok(json!({
                "status": "SUCCESS",
                "active_provider_id": state.providers.active_provider_id(),
                "task_routing": state.providers.task_routing_map(),
                "providers": state.providers.list_providers(),
                "pricing_catalog_updated_at": PRICING_CATALOG_UPDATED_AT,
            }))
        }

        "provider.upsert" => {
            let state = orch.active_profile_state()?;
            let cfg_val = payload.get("config").unwrap_or(payload);
            let mut cfg: ProviderConfig = serde_json::from_value(cfg_val.clone())
                .map_err(|e| format!("Invalid ProviderConfig: {e}"))?;
            if let Some(kind_str) = cfg_val.get("kind").and_then(|v| v.as_str()) {
                if let Some(parsed) = ProviderKind::parse(kind_str) {
                    cfg.kind = parsed;
                }
            }
            let api_key = payload.get("api_key").and_then(|v| v.as_str());
            let summary = state
                .providers
                .upsert_provider(cfg.clone(), api_key)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_PROVIDER_SAVED", &cfg.provider_id, request_id);
            Ok(json!({ "status": "SUCCESS", "provider": summary }))
        }

        "provider.set_active" => {
            let state = orch.active_profile_state()?;
            let pid = payload
                .get("provider_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "provider_id is required.".to_string())?;
            state
                .providers
                .set_active_provider(pid)
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "active_provider_id": pid }))
        }

        "provider.set_task_route" => {
            let state = orch.active_profile_state()?;
            let role_val = payload
                .get("task_role")
                .ok_or_else(|| "task_role is required.".to_string())?;
            let role: TaskRole = serde_json::from_value(role_val.clone())
                .map_err(|e| format!("Invalid task_role: {e}"))?;
            let pid = payload
                .get("provider_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string);
            let model = payload
                .get("model")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            state
                .providers
                .set_task_route(role, pid, model)
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "task_routing": state.providers.task_routing_map() }))
        }

        "provider.set_key" => {
            let state = orch.active_profile_state()?;
            let pid = payload
                .get("provider_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "provider_id is required.".to_string())?;
            let key = payload
                .get("api_key")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "api_key is required.".to_string())?;
            state
                .providers
                .set_provider_api_key(pid, key)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_PROVIDER_KEY_STORED_DPAPI", pid, request_id);
            Ok(json!({ "status": "SUCCESS", "provider_id": pid, "has_api_key": true }))
        }

        "provider.clear_key" => {
            let state = orch.active_profile_state()?;
            let pid = payload
                .get("provider_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "provider_id is required.".to_string())?;
            let removed = state
                .providers
                .clear_provider_api_key(pid)
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "provider_id": pid, "removed": removed }))
        }

        "provider.remove" => {
            let state = orch.active_profile_state()?;
            let pid = payload
                .get("provider_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "provider_id is required.".to_string())?;
            state
                .providers
                .remove_provider(pid)
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "removed_provider_id": pid }))
        }

        "provider.test" => {
            let state = orch.active_profile_state()?;
            let pid = payload
                .get("provider_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "provider_id is required.".to_string())?;
            let report = state
                .providers
                .test_provider_connection(pid, &CancellationToken::new())
                .await;
            Ok(json!({ "status": "SUCCESS", "report": report }))
        }

        "provider.models" => {
            let state = orch.active_profile_state()?;
            let pid = payload
                .get("provider_id")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| state.providers.active_provider_id());
            let models = state
                .providers
                .list_provider_models(&pid, &CancellationToken::new())
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "provider_id": pid, "models": models }))
        }

        "usage.snapshot" => {
            let state = orch.active_profile_state()?;
            Ok(json!({
                "status": "SUCCESS",
                "usage": state.providers.usage_snapshot(),
            }))
        }

        // -------------------------------------------------------------------
        // External Service Connectors
        // -------------------------------------------------------------------
        "connector.list" => {
            let state = orch.active_profile_state()?;
            Ok(json!({
                "status": "SUCCESS",
                "connectors": state.connectors.list_connectors(),
            }))
        }

        "connector.configure" => {
            let state = orch.active_profile_state()?;
            let cfg_val = payload.get("config").unwrap_or(payload);
            let cfg: ConnectorConfig = serde_json::from_value(cfg_val.clone())
                .map_err(|e| format!("Invalid ConnectorConfig: {e}"))?;
            let summary = state
                .connectors
                .configure_connector(cfg)
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "connector": summary }))
        }

        "connector.oauth_begin" => {
            let state = orch.active_profile_state()?;
            let cid = payload
                .get("connector_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "connector_id is required.".to_string())?;
            let redirect_uri = payload
                .get("redirect_uri")
                .and_then(|v| v.as_str())
                .unwrap_or("http://127.0.0.1:49210/oauth/callback");
            let client_id = payload.get("client_id").and_then(|v| v.as_str());
            let scopes = payload.get("scopes").and_then(|v| v.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            });
            let pkce = state
                .connectors
                .begin_oauth_pkce(cid, client_id, redirect_uri, scopes)
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "pkce": pkce }))
        }

        "connector.oauth_complete" => {
            let state = orch.active_profile_state()?;
            let cid = payload
                .get("connector_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "connector_id is required.".to_string())?;
            let code = payload
                .get("code")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "code is required.".to_string())?;
            let oauth_state = payload
                .get("state")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "state is required.".to_string())?;
            let client_id = payload.get("client_id").and_then(|v| v.as_str());
            let summary = state
                .connectors
                .complete_oauth_exchange(cid, client_id, code, oauth_state)
                .await
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_CONNECTOR_OAUTH_CONNECTED", cid, request_id);
            Ok(json!({ "status": "SUCCESS", "connector": summary }))
        }

        "connector.set_token" => {
            let state = orch.active_profile_state()?;
            let cid = payload
                .get("connector_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "connector_id is required.".to_string())?;
            let token = payload
                .get("token")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "token is required.".to_string())?;
            let label = payload
                .get("account_label")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let scopes = payload.get("scopes").and_then(|v| v.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            });
            let summary = state
                .connectors
                .set_personal_token(cid, token, scopes, label)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_CONNECTOR_TOKEN_SET_DPAPI", cid, request_id);
            Ok(json!({ "status": "SUCCESS", "connector": summary }))
        }

        "connector.test" => {
            let state = orch.active_profile_state()?;
            let cid = payload
                .get("connector_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "connector_id is required.".to_string())?;
            let res = state
                .connectors
                .test_connector(cid)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "result": res }))
        }

        "connector.disconnect" => {
            let state = orch.active_profile_state()?;
            let cid = payload
                .get("connector_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "connector_id is required.".to_string())?;
            let summary = state
                .connectors
                .disconnect_connector(cid)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_CONNECTOR_DISCONNECTED", cid, request_id);
            Ok(json!({ "status": "SUCCESS", "connector": summary }))
        }

        "connector.invoke" => {
            let state = orch.active_profile_state()?;
            let cid = payload
                .get("connector_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "connector_id is required.".to_string())?;
            let op = payload
                .get("operation")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "operation is required.".to_string())?;
            let args = payload.get("args").cloned().unwrap_or_else(|| json!({}));
            let res = state
                .connectors
                .invoke_operation(cid, op, &args)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "result": res }))
        }

        // -------------------------------------------------------------------
        // Skills Management
        // -------------------------------------------------------------------
        "skill.list" => {
            let state = orch.active_profile_state()?;
            Ok(json!({
                "status": "SUCCESS",
                "skills": state.skills.list_skills(),
            }))
        }

        "skill.set_enabled" => {
            let state = orch.active_profile_state()?;
            let sid = payload
                .get("skill_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "skill_id is required.".to_string())?;
            let enabled = payload
                .get("enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            state.skills.set_enabled(sid, enabled)?;
            audit_v5(orch, "V5_SKILL_TOGGLED", sid, request_id);
            Ok(json!({ "status": "SUCCESS", "skill_id": sid, "enabled": enabled }))
        }

        "skill.install" => {
            let state = orch.active_profile_state()?;
            let sid = payload
                .get("skill_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "skill_id is required.".to_string())?;
            let name = payload.get("name").and_then(|v| v.as_str()).unwrap_or(sid);
            let desc = payload
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let instructions = payload
                .get("instructions")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "instructions is required.".to_string())?;
            let triggers = string_array_field(payload, "triggers");
            let permissions = string_array_field(payload, "permissions");
            let skill = state.skills.install_declarative_skill(
                sid,
                name,
                desc,
                instructions,
                triggers,
                permissions,
            )?;
            audit_v5(orch, "V5_SKILL_INSTALLED", sid, request_id);
            Ok(json!({ "status": "SUCCESS", "skill": skill }))
        }

        "skill.delete" => {
            let state = orch.active_profile_state()?;
            let sid = payload
                .get("skill_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "skill_id is required.".to_string())?;
            let removed = state.skills.delete_profile_skill(sid)?;
            Ok(json!({ "status": "SUCCESS", "skill_id": sid, "removed": removed }))
        }

        // -------------------------------------------------------------------
        // Profile-Scoped Memory Controls (Edit / Clear Category / Export / Enable)
        // -------------------------------------------------------------------
        "memory.edit" => {
            let id = payload
                .get("id")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| "id is required.".to_string())?;
            let fact = payload
                .get("fact")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "fact is required.".to_string())?
                .trim()
                .to_string();
            let cat = payload
                .get("category")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || {
                mem.structured.update_fact(id, &fact, cat.as_deref())
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "updated": updated }))
        }

        "memory.clear_category" => {
            let cat = payload
                .get("category")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "category is required.".to_string())?
                .to_string();
            let mem = orch.active_memory();
            let deleted =
                tokio::task::spawn_blocking(move || mem.structured.clear_facts_by_category(&cat))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "deleted_count": deleted }))
        }

        "memory.categories" => {
            let mem = orch.active_memory();
            let cats = tokio::task::spawn_blocking(move || mem.structured.list_fact_categories())
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "categories": cats }))
        }

        "memory.export" => {
            let mem = orch.active_memory();
            let active = orch.v5.profiles.active_profile();
            let facts = tokio::task::spawn_blocking(move || mem.structured.get_facts(None, 2000))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "profile_id": active.profile_id,
                "assistant_name": active.identity.name,
                "count": facts.len(),
                "facts": facts,
            }))
        }

        "memory.set_enabled" => {
            let pid = target_profile_id(orch, payload);
            let enabled = payload
                .get("enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let mut rec = orch
                .v5
                .profiles
                .get_profile(&pid)
                .map_err(|e| e.to_string())?;
            rec.privacy.memory_enabled = enabled;
            let updated = orch
                .v5
                .profiles
                .update_profile(rec)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "memory_enabled": updated.privacy.memory_enabled,
            }))
        }

        _ => Err(format!("Unknown V5 IPC action: '{action}'")),
    }
}

fn target_profile_id(orch: &SonOrchestrator, payload: &Value) -> String {
    payload
        .get("profile_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| orch.v5.profiles.active_profile_id())
}

fn apply_profile_patch(rec: &mut ProfileRecord, payload: &Value) -> Result<(), String> {
    if let Some(owner) = payload.get("owner_display_name").and_then(|v| v.as_str()) {
        if !owner.trim().is_empty() {
            rec.owner_display_name = owner.trim().to_string();
        }
    }
    if let Some(aname) = payload.get("assistant_name").and_then(|v| v.as_str()) {
        if !aname.trim().is_empty() {
            rec.identity.name = aname.trim().to_string();
        }
    }
    if let Some(id_val) = payload.get("identity") {
        if let Ok(id) = serde_json::from_value::<AssistantIdentity>(id_val.clone()) {
            rec.identity = id;
        }
    }
    if let Some(preset_str) = payload.get("personality_preset").and_then(|v| v.as_str()) {
        if let Some(preset) = parse_preset(preset_str) {
            rec.personality.preset = preset;
        }
    }
    if let Some(p_val) = payload.get("personality") {
        if let Ok(p) = serde_json::from_value::<PersonalityProfile>(p_val.clone()) {
            rec.personality = p;
        }
    }
    if let Some(c_val) = payload.get("communication") {
        if let Ok(c) = serde_json::from_value::<CommunicationStyle>(c_val.clone()) {
            rec.communication = c;
        }
    }
    if let Some(v_val) = payload.get("voice") {
        if let Ok(v) = serde_json::from_value::<VoicePreferences>(v_val.clone()) {
            rec.voice = v;
        }
    }
    if let Some(op) = payload
        .get("operating_mode")
        .and_then(|v| v.as_str())
        .and_then(OperatingMode::parse)
    {
        rec.operating_mode = op;
    }
    if let Some(am) = payload
        .get("default_agent_mode")
        .and_then(|v| v.as_str())
        .and_then(AgentMode::parse)
    {
        rec.default_agent_mode = am;
    }
    if let Some(priv_val) = payload.get("privacy") {
        if let Ok(p) = serde_json::from_value::<PrivacySettings>(priv_val.clone()) {
            rec.privacy = p;
        }
    }
    if payload.get("favorite_apps").is_some() {
        rec.favorite_apps = string_array_field(payload, "favorite_apps");
    }
    if payload.get("favorite_services").is_some() {
        rec.favorite_services = string_array_field(payload, "favorite_services");
    }
    if let Some(w) = payload.get("work_context").and_then(|v| v.as_str()) {
        rec.work_context = w.to_string();
    }
    if let Some(proj) = payload.get("project_context").and_then(|v| v.as_str()) {
        rec.project_context = proj.to_string();
    }
    Ok(())
}

fn parse_preset(raw: &str) -> Option<PersonalityPreset> {
    match raw
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_")
        .as_str()
    {
        "professional" => Some(PersonalityPreset::Professional),
        "friendly" | "friday" => Some(PersonalityPreset::Friendly),
        "concise" => Some(PersonalityPreset::Concise),
        "analytical" | "nova" => Some(PersonalityPreset::Analytical),
        "creative" => Some(PersonalityPreset::Creative),
        "technical" | "jarvis" => Some(PersonalityPreset::Technical),
        "research_oriented" | "research" | "sage" => Some(PersonalityPreset::ResearchOriented),
        "supportive" | "atlas" => Some(PersonalityPreset::Supportive),
        "custom" => Some(PersonalityPreset::Custom),
        _ => None,
    }
}

fn string_array_field(val: &Value, key: &str) -> Vec<String> {
    val.get(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| {
                    x.as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn audit_v5(orch: &SonOrchestrator, event_type: &str, subject: &str, request_id: &str) {
    let mut details = BTreeMap::new();
    details.insert("subject".to_string(), json!(subject));
    orch.audit.log_event(AuditEventInput {
        event_type,
        actor: &orch.v5.profiles.active_profile().owner_id,
        session_id: "v5_platform",
        request_id: Some(request_id),
        tool_name: Some(event_type),
        arguments: None,
        risk_level: Some("LOW"),
        approval_id: None,
        status: "SUCCESS",
        details,
    });
}
