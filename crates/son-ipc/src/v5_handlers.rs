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
            let pid = resolve_authorized_profile_id(orch, payload)?;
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
            let pid = resolve_authorized_profile_id(orch, payload)?;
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
            let pid = resolve_authorized_profile_id(orch, payload)?;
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
            let pid = resolve_authorized_profile_id(orch, payload)?;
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
            let pid = resolve_authorized_profile_id(orch, payload)?;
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
            let pid = resolve_authorized_profile_id(orch, payload)?;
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
                "manifests": son_connectors::builtin_manifests(),
            }))
        }

        "connector.manifests" => Ok(json!({
            "status": "SUCCESS",
            "manifests": son_connectors::builtin_manifests(),
        })),

        "connector.set_permission_policy" => {
            let state = orch.active_profile_state()?;
            let cid = payload
                .get("connector_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "connector_id is required.".to_string())?;
            let raw_tier = payload
                .get("permission_tier")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "permission_tier is required.".to_string())?;
            let tier = son_connectors::ConnectorPermissionTier::parse(raw_tier)
                .ok_or_else(|| format!("Unknown permission_tier '{raw_tier}'."))?;
            let allowed_ops: Vec<String> = payload
                .get("allowed_operations")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let summary = state
                .connectors
                .set_permission_policy(cid, tier, allowed_ops)
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V6_CONNECTOR_POLICY_UPDATED", cid, request_id);
            Ok(json!({ "status": "SUCCESS", "connector": summary }))
        }

        "connector.configure" => {
            let state = orch.active_profile_state()?;
            let cfg_val = payload.get("config").unwrap_or(payload);
            let merged_val = if let Some(cid) = cfg_val.get("connector_id").and_then(|v| v.as_str()) {
                if let Some(existing) = state.connectors.get_connector(cid) {
                    let mut base_obj = serde_json::to_value(&existing).unwrap_or_else(|_| json!({}));
                    if let (Some(dst), Some(src)) = (base_obj.as_object_mut(), cfg_val.as_object()) {
                        for (k, v) in src {
                            dst.insert(k.clone(), v.clone());
                        }
                    }
                    base_obj
                } else {
                    cfg_val.clone()
                }
            } else {
                cfg_val.clone()
            };
            let cfg: ConnectorConfig = serde_json::from_value(merged_val)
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
            let use_loopback = payload
                .get("use_loopback")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let client_id = payload.get("client_id").and_then(|v| v.as_str());
            let scopes = payload.get("scopes").and_then(|v| v.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            });
            let pkce = if use_loopback {
                let timeout_secs = payload
                    .get("timeout_secs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(180);
                state
                    .connectors
                    .begin_loopback_oauth(cid, client_id, scopes, timeout_secs)
                    .await
                    .map_err(|e| e.to_string())?
            } else {
                let redirect_uri = payload
                    .get("redirect_uri")
                    .and_then(|v| v.as_str())
                    .unwrap_or("http://127.0.0.1:49210/oauth/callback");
                state
                    .connectors
                    .begin_oauth_pkce(cid, client_id, redirect_uri, scopes)
                    .map_err(|e| e.to_string())?
            };
            Ok(json!({ "status": "SUCCESS", "pkce": pkce }))
        }

        "connector.oauth_status" => {
            let state = orch.active_profile_state()?;
            let sid = payload
                .get("session_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "session_id is required.".to_string())?;
            let cid = payload.get("connector_id").and_then(|v| v.as_str());
            let loopback = state.connectors.loopback_oauth_status(sid);
            let connector = cid.and_then(|id| {
                state
                    .connectors
                    .list_connectors()
                    .into_iter()
                    .find(|c| c.config.connector_id == id)
            });
            Ok(json!({ "status": "SUCCESS", "loopback": loopback, "connector": connector }))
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
                .disconnect_connector_async(cid)
                .await
                .map_err(|e| e.to_string())?;
            audit_v5(orch, "V5_CONNECTOR_DISCONNECTED", cid, request_id);
            Ok(json!({ "status": "SUCCESS", "connector": summary }))
        }

        "connector.invoke" => {
            let state = orch.active_profile_state()?;
            let active_profile = orch.v5.profiles.active_profile();
            let cid = payload
                .get("connector_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "connector_id is required.".to_string())?;
            let op = payload
                .get("operation")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "operation is required.".to_string())?;
            let args = payload.get("args").cloned().unwrap_or_else(|| json!({}));
            let is_write = matches!(
                op,
                "create_issue"
                    | "create_event"
                    | "send_message"
                    | "upload_text_file"
                    | "send_mail"
                    | "post_message"
                    | "create_page"
            );
            let approval_id = payload.get("approval_id").and_then(|v| v.as_str());

            if is_write {
                state.connectors.allow_tools_in_policy(&orch.policy);
                let tool_name = format!("conn.{cid}.{op}");
                let conn_cfg = state
                    .connectors
                    .get_connector(cid)
                    .ok_or_else(|| format!("Unknown connector '{cid}'."))?;
                let mut bound_args = args.clone();
                if let Some(obj) = bound_args.as_object_mut() {
                    obj.insert(
                        "_bound_profile_id".to_string(),
                        json!(active_profile.profile_id),
                    );
                    obj.insert("_bound_connector_id".to_string(), json!(cid));
                    obj.insert(
                        "_bound_account_label".to_string(),
                        json!(conn_cfg.account_label.unwrap_or_default()),
                    );
                }
                let actor = payload
                    .get("user_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("usr_primary");
                let session_id = payload
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ipc_connector_session");
                let decision = orch.policy.evaluate_action(
                    &tool_name,
                    &bound_args,
                    actor,
                    session_id,
                    approval_id,
                    Some(son_security::policy::RiskTier::High),
                );
                if !decision.allowed {
                    return Ok(json!({
                        "status": if decision.requires_approval && approval_id.is_none() { "PENDING_APPROVAL" } else { "BLOCKED" },
                        "approval_id": decision.approval_id,
                        "message": decision.reason,
                        "preview": {
                            "profile_id": active_profile.profile_id,
                            "connector_id": cid,
                            "operation": op,
                            "arguments": decision.sanitized_arguments,
                        }
                    }));
                }
            }

            let res = state
                .connectors
                .invoke_operation_with_approval(cid, op, &args, approval_id)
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

        "skill.propose_and_validate" => {
            let state = orch.active_profile_state()?;
            let proposal: son_core::SkillProposal = serde_json::from_value(payload.clone())
                .map_err(|e| format!("Invalid SkillProposal: {e}"))?;
            let approved = payload
                .get("operator_approved")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let sid = proposal.skill_id.clone();
            let res = state.skills.create_validated_skill(proposal, approved)?;
            audit_v5(orch, "V6_SKILL_VALIDATED", &sid, request_id);
            Ok(json!({ "status": "SUCCESS", "result": res }))
        }

        "skill.check_permission" => {
            let state = orch.active_profile_state()?;
            let sid = payload
                .get("skill_id")
                .and_then(|v| v.as_str())
                .ok_or("skill_id is required")?;
            let tool = payload
                .get("tool_name")
                .and_then(|v| v.as_str())
                .ok_or("tool_name is required")?;
            let check = state.skills.check_tool_permission(sid, tool);
            Ok(json!({
                "status": "SUCCESS",
                "allowed": check.is_ok(),
                "reason": check.err(),
            }))
        }

        "research.verify_artifact" => {
            let raw_path = payload
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or("path is required")?;
            let validated_path = son_windows::SafeFilesystem::validate_path(raw_path, false)
                .map_err(|e| format!("Blocked unsafe artifact path: {e}"))?;
            let report = tokio::task::spawn_blocking(move || {
                son_core::verify_generated_artifact(&validated_path)
            })
            .await
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "artifact": report }))
        }

        "monitoring.summary" => {
            let mem = orch.active_memory();
            let now = chrono::Utc::now().to_rfc3339();
            let overdue = tokio::task::spawn_blocking(move || mem.structured.list_overdue_items(&now))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            let pending_approvals = orch.approvals.list_pending();
            let snap = orch.health.snapshot();
            let unavailable: Vec<String> = snap
                .components
                .values()
                .filter(|c| !c.readiness || !c.liveness)
                .map(|c| c.component_id.clone())
                .collect();
            let routine_runs = orch
                .active_automation()
                .store
                .list_recent_runs(15)
                .unwrap_or_default();
            Ok(json!({
                "status": "SUCCESS",
                "overdue_goals": overdue.overdue_goals,
                "overdue_milestones": overdue.overdue_milestones,
                "pending_approvals_count": pending_approvals.len(),
                "pending_approvals": pending_approvals.into_iter().map(|a| a.to_public_json()).collect::<Vec<_>>(),
                "unavailable_services": unavailable,
                "recent_routine_runs": routine_runs,
            }))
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
            let pid = resolve_authorized_profile_id(orch, payload)?;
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

        "memory.add" => {
            let fact = payload
                .get("fact")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("fact is required")?
                .to_string();
            let cat = payload
                .get("category")
                .and_then(|v| v.as_str())
                .unwrap_or("general")
                .to_string();
            let mem = orch.active_memory();
            tokio::task::spawn_blocking(move || mem.remember_fact(&fact, &cat))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS" }))
        }

        "memory.list_all" => {
            let cat = payload.get("category").and_then(|v| v.as_str()).map(str::to_string);
            let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(100) as usize;
            let mem = orch.active_memory();
            let facts = tokio::task::spawn_blocking(move || {
                mem.structured.get_facts_including_excluded(cat.as_deref(), limit)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "facts": facts, "count": facts.len() }))
        }

        "memory.pin" => {
            let fact_id = payload.get("id").and_then(|v| v.as_i64()).ok_or("id is required")?;
            let pinned = payload.get("pinned").and_then(|v| v.as_bool()).unwrap_or(true);
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || mem.structured.pin_fact(fact_id, pinned))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "updated": updated, "pinned": pinned }))
        }

        "memory.exclude" => {
            let fact_id = payload.get("id").and_then(|v| v.as_i64()).ok_or("id is required")?;
            let excluded = payload.get("excluded").and_then(|v| v.as_bool()).unwrap_or(true);
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || mem.structured.exclude_fact(fact_id, excluded))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "updated": updated, "excluded": excluded }))
        }

        "memory.confirm" => {
            let fact_id = payload.get("id").and_then(|v| v.as_i64()).ok_or("id is required")?;
            let status = payload
                .get("confirmation_status")
                .and_then(|v| v.as_str())
                .unwrap_or("confirmed")
                .to_string();
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || mem.structured.confirm_fact(fact_id, &status))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "updated": updated }))
        }

        "memory.prune_expired" => {
            let decay = payload.get("decay_factor").and_then(|v| v.as_f64()).unwrap_or(0.95);
            let mem = orch.active_memory();
            let (deleted, decayed) =
                tokio::task::spawn_blocking(move || mem.structured.apply_decay_and_prune_expired(decay))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "expired_deleted": deleted, "decayed": decayed }))
        }

        "memory.summaries" => {
            let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let mem = orch.active_memory();
            let list = tokio::task::spawn_blocking(move || mem.structured.list_conversation_summaries(limit))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "summaries": list }))
        }

        "memory.summarize_add" => {
            let date = payload.get("session_date").and_then(|v| v.as_str()).unwrap_or("today").to_string();
            let summary = payload.get("summary").and_then(|v| v.as_str()).ok_or("summary required")?.to_string();
            let topics: Vec<String> = payload
                .get("key_topics")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let mem = orch.active_memory();
            let rec = tokio::task::spawn_blocking(move || {
                mem.structured.upsert_conversation_summary(&date, &summary, &topics)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "summary": rec }))
        }

        "memory.summarize_delete" => {
            let id = payload.get("id").and_then(|v| v.as_i64()).ok_or("id is required")?;
            let mem = orch.active_memory();
            let deleted = tokio::task::spawn_blocking(move || mem.structured.delete_conversation_summary(id))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "deleted": deleted }))
        }

        // -------------------------------------------------------------------
        // Side Conversations (`conversation.*`)
        // -------------------------------------------------------------------
        "conversation.list" => {
            let include_archived = payload.get("include_archived").and_then(|v| v.as_bool()).unwrap_or(false);
            let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let mem = orch.active_memory();
            let list = tokio::task::spawn_blocking(move || mem.structured.list_conversations(include_archived, limit))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "conversations": list }))
        }

        "conversation.create" => {
            let cid = payload
                .get("conversation_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("conv_{}", uuid::Uuid::new_v4().simple()));
            let title = payload.get("title").and_then(|v| v.as_str()).map(str::to_string);
            let project_id = payload.get("project_id").and_then(|v| v.as_str()).map(str::to_string);
            let goal_id = payload.get("goal_id").and_then(|v| v.as_str()).map(str::to_string);
            let mem = orch.active_memory();
            let rec = tokio::task::spawn_blocking(move || {
                mem.structured.create_or_touch_conversation(
                    &cid,
                    title.as_deref(),
                    project_id.as_deref(),
                    goal_id.as_deref(),
                )
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "conversation": rec }))
        }

        "conversation.messages" => {
            let cid = payload
                .get("conversation_id")
                .and_then(|v| v.as_str())
                .ok_or("conversation_id is required")?
                .to_string();
            let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(100) as usize;
            let mem = orch.active_memory();
            let msgs = tokio::task::spawn_blocking(move || mem.structured.get_conversation_messages(&cid, limit))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "messages": msgs }))
        }

        "conversation.rename" => {
            let cid = payload.get("conversation_id").and_then(|v| v.as_str()).ok_or("conversation_id required")?.to_string();
            let title = payload.get("title").and_then(|v| v.as_str()).ok_or("title required")?.to_string();
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || mem.structured.rename_conversation(&cid, &title))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "updated": updated }))
        }

        "conversation.archive" => {
            let cid = payload.get("conversation_id").and_then(|v| v.as_str()).ok_or("conversation_id required")?.to_string();
            let archived = payload.get("archived").and_then(|v| v.as_bool()).unwrap_or(true);
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || mem.structured.archive_conversation(&cid, archived))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "updated": updated }))
        }

        "conversation.delete" => {
            let cid = payload.get("conversation_id").and_then(|v| v.as_str()).ok_or("conversation_id required")?.to_string();
            let mem = orch.active_memory();
            let deleted = tokio::task::spawn_blocking(move || mem.structured.delete_conversation(&cid))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "deleted": deleted }))
        }

        // -------------------------------------------------------------------
        // Projects & Goals (`project.*`, `goal.*`)
        // -------------------------------------------------------------------
        "project.create" => {
            let name = payload.get("name").and_then(|v| v.as_str()).ok_or("name required")?.to_string();
            let description = payload.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let objective = payload.get("objective").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let workspace_path = payload.get("workspace_path").and_then(|v| v.as_str()).map(str::to_string);
            let priority = payload.get("priority").and_then(|v| v.as_i64()).unwrap_or(2);
            let deadline = payload.get("deadline").and_then(|v| v.as_str()).map(str::to_string);
            let autonomy_level = payload
                .get("autonomy_level")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .min(4) as u8;
            let approval_policy = payload
                .get("approval_policy")
                .and_then(|v| v.as_str())
                .unwrap_or("ask_protected")
                .to_string();
            let profile_id = orch
                .active_profile_state()
                .ok()
                .map(|p| p.profile_id.clone());
            let tags: Vec<String> = payload
                .get("tags")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let mem = orch.active_memory();
            let rec = tokio::task::spawn_blocking(move || {
                mem.structured.create_project_v8(
                    &name,
                    &description,
                    &objective,
                    workspace_path.as_deref(),
                    priority,
                    deadline.as_deref(),
                    autonomy_level,
                    &approval_policy,
                    profile_id.as_deref(),
                    &tags,
                )
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "project": rec }))
        }

        "project.list" => {
            let status_filter = payload.get("status").and_then(|v| v.as_str()).map(str::to_string);
            let mem = orch.active_memory();
            let projects = tokio::task::spawn_blocking(move || mem.structured.list_projects(status_filter.as_deref()))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "projects": projects }))
        }

        "project.update_status" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let status = payload.get("status").and_then(|v| v.as_str()).ok_or("status required")?.to_string();
            let summary = payload.get("summary").and_then(|v| v.as_str()).map(str::to_string);
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || {
                mem.structured.update_project_status(&pid, &status, summary.as_deref())
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "updated": updated }))
        }

        "project.delete" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let mem = orch.active_memory();
            let deleted = tokio::task::spawn_blocking(move || mem.structured.delete_project(&pid))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "deleted": deleted }))
        }

        // V8.0 Project Lifecycle, Planning, Artifacts, Decisions, Scoped Memory & Recovery
        "project.update" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let name = payload.get("name").and_then(|v| v.as_str()).map(str::to_string);
            let description = payload.get("description").and_then(|v| v.as_str()).map(str::to_string);
            let objective = payload.get("objective").and_then(|v| v.as_str()).map(str::to_string);
            let workspace_path = payload.get("workspace_path").and_then(|v| v.as_str()).map(str::to_string);
            let priority = payload.get("priority").and_then(|v| v.as_i64());
            let deadline = payload.get("deadline").and_then(|v| v.as_str()).map(str::to_string);
            let summary = payload.get("summary").and_then(|v| v.as_str()).map(str::to_string);
            let req_autonomy = payload.get("autonomy_level").and_then(|v| v.as_u64()).map(|v| v.min(4) as u8);
            let by_agent = payload.get("initiated_by_agent").and_then(|v| v.as_bool()).unwrap_or(false);
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || -> Result<Option<son_memory::ProjectRecord>, String> {
                if let Some(target_lvl) = req_autonomy {
                    if let Some(existing) = mem.structured.get_project(&pid).map_err(|e| e.to_string())? {
                        son_core::validate_autonomy_change(
                            son_core::AutonomyLevel::from_u8(existing.autonomy_level),
                            son_core::AutonomyLevel::from_u8(target_lvl),
                            by_agent,
                        )?;
                    }
                }
                mem.structured
                    .update_project(
                        &pid,
                        name.as_deref(),
                        description.as_deref(),
                        objective.as_deref(),
                        workspace_path.as_deref(),
                        priority,
                        deadline.as_deref(),
                        summary.as_deref(),
                        req_autonomy,
                    )
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| e.to_string())??;
            Ok(json!({ "status": "SUCCESS", "project": updated }))
        }

        "project.pause" | "project.resume" | "project.archive" | "project.complete" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let summary = payload.get("summary").and_then(|v| v.as_str()).map(str::to_string);
            let next_status = match action {
                "project.pause" => "paused",
                "project.resume" => "active",
                "project.archive" => "archived",
                _ => "completed",
            };
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || {
                mem.structured.update_project_status(&pid, next_status, summary.as_deref())
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "updated": updated, "project_status": next_status }))
        }

        "project.get_detail" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let mem = orch.active_memory();
            let detail = tokio::task::spawn_blocking(move || mem.structured.get_project_detail(&pid))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Project not found.".to_string())?;
            Ok(json!({ "status": "SUCCESS", "detail": detail }))
        }

        "project.plan" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let persist = payload.get("persist").and_then(|v| v.as_bool()).unwrap_or(true);
            let use_llm = payload.get("use_llm").and_then(|v| v.as_bool()).unwrap_or(false);
            let preferred_model = payload.get("preferred_model").and_then(|v| v.as_str()).map(str::to_string);
            let refinement = payload.get("refinement").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
            let constraints: Vec<String> = payload
                .get("constraints")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let caps = orch.registry.list_capability_descriptors();
            let installed_models: Vec<String> = orch
                .ollama
                .list_models()
                .await
                .unwrap_or_default();
            let mem = orch.active_memory();
            let refinement_c = refinement.clone();
            let constraints_c = constraints.clone();
            let (project_for_llm, draft, preserved_completed_ids) = tokio::task::spawn_blocking(move || -> Result<(son_memory::ProjectRecord, son_core::ProjectPlanDraft, std::collections::BTreeSet<String>), String> {
                let mut project = mem
                    .structured
                    .get_project(&pid)
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "Project not found.".to_string())?;
                // Preserve completed tasks across multi-turn plan revisions.
                let existing_tasks = mem.structured.list_project_tasks(&pid).map_err(|e| e.to_string())?;
                let completed_ids: std::collections::BTreeSet<String> = existing_tasks
                    .iter()
                    .filter(|t| t.status == son_memory::V8TaskStatus::Completed)
                    .map(|t| t.task_id.clone())
                    .collect();

                // Persist explicit multi-turn refinement constraints as project decisions without erasing original objective.
                if let Some(ref ref_txt) = refinement_c {
                    let _ = mem.structured.add_project_decision(&pid, &format!("Constraint: {ref_txt}"), "Multi-turn planning constraint", "user");
                }
                for c in &constraints_c {
                    if !c.trim().is_empty() {
                        let _ = mem.structured.add_project_decision(&pid, &format!("Constraint: {}", c.trim()), "Explicit planning constraint", "user");
                    }
                }

                // Append active recorded constraints to the planning objective while keeping original intact.
                let detail = mem.structured.get_project_detail(&pid).map_err(|e| e.to_string())?;
                let active_constraints: Vec<String> = detail
                    .map(|d| {
                        d.decisions
                            .into_iter()
                            .filter(|dec| dec.title.starts_with("Constraint:"))
                            .map(|dec| dec.title)
                            .collect()
                    })
                    .unwrap_or_default();
                if !active_constraints.is_empty() {
                    let base = if project.objective.trim().is_empty() { project.description.clone() } else { project.objective.clone() };
                    project.objective = format!("{base}\nActive constraints:\n- {}", active_constraints.join("\n- "));
                }

                let goals = mem
                    .structured
                    .list_goals(Some(&pid), None)
                    .map_err(|e| e.to_string())?;
                let draft = son_core::build_project_plan_draft(
                    &project,
                    &goals,
                    &caps,
                    &installed_models,
                    son_core::AutonomyLevel::from_u8(project.autonomy_level),
                )?;
                if persist && !use_llm {
                    for t in &draft.tasks {
                        let full_tid = format!("{pid}_{}", t.step_id);
                        if completed_ids.contains(&full_tid) {
                            continue;
                        }
                        let status = if t.requires_approval {
                            son_memory::V8TaskStatus::WaitingForApproval
                        } else if t.depends_on.is_empty()
                            || t.depends_on.iter().all(|d| completed_ids.contains(&format!("{pid}_{d}")))
                        {
                            son_memory::V8TaskStatus::Ready
                        } else {
                            son_memory::V8TaskStatus::Pending
                        };
                        let _ = mem
                            .structured
                            .upsert_project_task(
                                Some(&full_tid),
                                &pid,
                                None,
                                t.milestone_id.as_deref(),
                                &t.title,
                                &t.objective,
                                &json!({ "estimated_resources": t.estimated_resources }),
                                status,
                                project.priority,
                                &t.complexity,
                                &t.depends_on
                                    .iter()
                                    .map(|d| format!("{pid}_{d}"))
                                    .collect::<Vec<_>>(),
                                Some(&t.tool_name),
                                &t.tool_args,
                                t.requires_approval,
                                t.idempotent,
                                &t.verification_criteria,
                                None,
                            )
                            .map_err(|e| e.to_string())?;
                    }
                    let _ = mem.structured.record_project_event(
                        &pid,
                        None,
                        "project_planned",
                        "planner",
                        &format!("Generated {} dependency-aware task(s) (preserved {} completed)", draft.tasks.len(), completed_ids.len()),
                        &json!({ "parallel_groups": draft.parallel_groups }),
                    );
                }
                Ok((project, draft, completed_ids))
            })
            .await
            .map_err(|e| e.to_string())??;

            if use_llm {
                let raw_user = payload.get("user_id").and_then(|v| v.as_str()).unwrap_or("usr_primary");
                let user_id = orch.identity.resolve_user_id(raw_user).unwrap_or_else(|| raw_user.to_string());
                let sess_id = payload.get("session_id").and_then(|v| v.as_str()).unwrap_or("");
                let wf = orch
                    .workflow
                    .create_workflow(&draft.objective, &user_id, sess_id)
                    .map_err(|e| e.to_string())?;
                let first_res = orch
                    .workflow
                    .plan_workflow(
                        &wf.workflow_id,
                        None,
                        preferred_model.as_deref(),
                        &user_id,
                        false,
                    )
                    .await;
                let mut repair_attempted = false;
                let mut repair_succeeded = false;
                let mut initial_error: Option<String> = None;
                let wf_detail = match first_res {
                    Ok(detail) => detail,
                    Err(err) => {
                        let msg = err.to_string();
                        let msg_l = msg.to_ascii_lowercase();
                        let is_policy_or_scope = msg_l.contains("security policy")
                            || msg_l.contains("unauthorized")
                            || msg_l.contains("denied")
                            || msg_l.contains("traversal")
                            || msg_l.contains("blocked");
                        if son_workflow::is_repairable_validation_error(&err) && !is_policy_or_scope
                        {
                            // V8.1: Maximum ONE automatic self-repair attempt on recoverable schema error only.
                            repair_attempted = true;
                            initial_error = Some(msg.clone());
                            match orch
                                .workflow
                                .plan_workflow(
                                    &wf.workflow_id,
                                    None,
                                    preferred_model.as_deref(),
                                    &user_id,
                                    true,
                                )
                                .await
                            {
                                Ok(repaired) => {
                                    repair_succeeded = true;
                                    let mem_ev = orch.active_memory();
                                    let pid_ev = project_for_llm.project_id.clone();
                                    let init_ev = msg.clone();
                                    let _ = tokio::task::spawn_blocking(move || {
                                        mem_ev.structured.record_project_event(
                                            &pid_ev,
                                            None,
                                            "plan_self_repaired",
                                            "planner",
                                            "Single-pass repair succeeded after recoverable schema error.",
                                            &json!({ "initial_error": init_ev, "attempts": 1 }),
                                        )
                                    })
                                    .await;
                                    repaired
                                }
                                Err(rep_err) => {
                                    let rep_msg = rep_err.to_string();
                                    let mem_ev = orch.active_memory();
                                    let pid_ev = project_for_llm.project_id.clone();
                                    let init_ev = msg.clone();
                                    let rep_ev = rep_msg.clone();
                                    let _ = tokio::task::spawn_blocking(move || {
                                        mem_ev.structured.record_project_event(
                                            &pid_ev,
                                            None,
                                            "plan_repair_failed",
                                            "planner",
                                            "Single-pass repair exhausted (max 1 attempt); user intervention required.",
                                            &json!({ "initial_error": init_ev, "repair_error": rep_ev, "attempts": 1 }),
                                        )
                                    })
                                    .await;
                                    return Err(format!(
                                        "Single-pass plan repair failed (max 1 attempt). Initial: {msg} | Repair: {rep_msg}"
                                    ));
                                }
                            }
                        } else {
                            let mem_ev = orch.active_memory();
                            let pid_ev = project_for_llm.project_id.clone();
                            let err_ev = msg.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                mem_ev.structured.record_project_event(
                                    &pid_ev,
                                    None,
                                    "plan_rejected_non_repairable",
                                    "validator",
                                    "Plan error is non-repairable; automatic retry forbidden.",
                                    &json!({ "error": err_ev }),
                                )
                            })
                            .await;
                            return Err(msg);
                        }
                    }
                };
                if persist {
                    let mem_p = orch.active_memory();
                    let pid_c = project_for_llm.project_id.clone();
                    let prio = project_for_llm.priority;
                    let wf_id_c = wf.workflow_id.clone();
                    let steps = wf_detail.steps.clone();
                    let completed_c = preserved_completed_ids.clone();
                    tokio::task::spawn_blocking(move || -> Result<(), String> {
                        for s in &steps {
                            let full_tid = format!("{pid_c}_{}", s.step_id);
                            if completed_c.contains(&full_tid) {
                                continue;
                            }
                            let st = if s.requires_approval {
                                son_memory::V8TaskStatus::WaitingForApproval
                            } else if s.dependencies.is_empty()
                                || s.dependencies.iter().all(|d| completed_c.contains(&format!("{pid_c}_{d}")))
                            {
                                son_memory::V8TaskStatus::Ready
                            } else {
                                son_memory::V8TaskStatus::Pending
                            };
                            let _ = mem_p
                                .structured
                                .upsert_project_task(
                                    Some(&full_tid),
                                    &pid_c,
                                    None,
                                    None,
                                    &s.title,
                                    &s.description,
                                    &json!({ "planner": "llm_workflow_planner" }),
                                    st,
                                    prio,
                                    "medium",
                                    &s.dependencies.iter().map(|d| format!("{pid_c}_{d}")).collect::<Vec<_>>(),
                                    Some(&s.tool_name),
                                    &s.arguments,
                                    s.requires_approval,
                                    s.idempotent,
                                    &s.expected_result,
                                    Some(&wf_id_c),
                                )
                                .map_err(|e| e.to_string())?;
                        }
                        Ok(())
                    })
                    .await
                    .map_err(|e| e.to_string())??;
                }
                return Ok(json!({
                    "status": "SUCCESS",
                    "planner_mode": "llm_workflow_planner",
                    "preserved_completed_count": preserved_completed_ids.len(),
                    "repair_attempted": repair_attempted,
                    "repair_succeeded": repair_succeeded,
                    "initial_error": initial_error,
                    "workflow_id": wf.workflow_id,
                    "workflow": wf_detail,
                    "plan": draft,
                }));
            }
            Ok(json!({
                "status": "SUCCESS",
                "planner_mode": "deterministic_dag",
                "preserved_completed_count": preserved_completed_ids.len(),
                "plan": draft,
            }))
        }

        "project.attach_artifact" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let path_str = payload.get("path").and_then(|v| v.as_str()).ok_or("path required")?.to_string();
            let task_id = payload.get("task_id").and_then(|v| v.as_str()).map(str::to_string);
            let kind = payload.get("kind").and_then(|v| v.as_str()).unwrap_or("file").to_string();
            let mem = orch.active_memory();
            let art = tokio::task::spawn_blocking(move || {
                let p = std::path::Path::new(&path_str);
                let report = son_core::verify_generated_artifact(p);
                let sha = if report.exists && report.non_empty {
                    son_core::compute_file_sha256(p)
                } else {
                    None
                };
                mem.structured.attach_project_artifact(
                    &pid,
                    task_id.as_deref(),
                    &path_str,
                    &kind,
                    report.byte_size as i64,
                    sha.as_deref(),
                    report.structurally_valid,
                    &report.detail,
                )
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "artifact": art }))
        }

        "project.add_decision" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let title = payload.get("title").and_then(|v| v.as_str()).ok_or("title required")?.to_string();
            let rationale = payload.get("rationale").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let decided_by = payload.get("decided_by").and_then(|v| v.as_str()).unwrap_or("user").to_string();
            let mem = orch.active_memory();
            let dec = tokio::task::spawn_blocking(move || {
                mem.structured.add_project_decision(&pid, &title, &rationale, &decided_by)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "decision": dec }))
        }

        "project.add_memory" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let fact = payload.get("fact").and_then(|v| v.as_str()).ok_or("fact required")?.to_string();
            let category = payload.get("category").and_then(|v| v.as_str()).unwrap_or("project").to_string();
            let scope_raw = payload.get("memory_scope").and_then(|v| v.as_str()).unwrap_or("project_knowledge");
            let scope = son_memory::MemoryScope::parse_str(scope_raw);
            let expires_at = payload.get("expires_at").and_then(|v| v.as_str()).map(str::to_string);
            let pinned = payload.get("pinned").and_then(|v| v.as_bool()).unwrap_or(false);
            let mem = orch.active_memory();
            tokio::task::spawn_blocking(move || {
                mem.structured.store_scoped_memory(
                    &fact,
                    &category,
                    scope,
                    Some(&pid),
                    None,
                    expires_at.as_deref(),
                    pinned,
                )
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS" }))
        }

        "project.update_memory" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let id = payload.get("id").and_then(|v| v.as_i64()).ok_or("id required")?;
            let fact = payload.get("fact").and_then(|v| v.as_str()).ok_or("fact required")?.to_string();
            let scope = payload
                .get("memory_scope")
                .and_then(|v| v.as_str())
                .map(son_memory::MemoryScope::parse_str);
            let pinned = payload.get("pinned").and_then(|v| v.as_bool());
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || {
                mem.structured.update_scoped_memory(id, &pid, &fact, scope, pinned)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "updated": updated }))
        }

        "project.delete_memory" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let id = payload.get("id").and_then(|v| v.as_i64()).ok_or("id required")?;
            let mem = orch.active_memory();
            let deleted = tokio::task::spawn_blocking(move || mem.structured.delete_scoped_memory(id, &pid))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "deleted": deleted }))
        }

        "project.context_summary" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let max_chars = payload.get("max_chars").and_then(|v| v.as_u64()).unwrap_or(4000) as usize;
            let mem = orch.active_memory();
            let summary = tokio::task::spawn_blocking(move || mem.structured.summarize_project_context(&pid, max_chars))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "summary": summary }))
        }

        "project.execute_task" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let tid = payload.get("task_id").and_then(|v| v.as_str()).ok_or("task_id required")?.to_string();
            let approval_id = payload.get("approval_id").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
            let is_recurring = payload.get("is_configured_recurring").and_then(|v| v.as_bool()).unwrap_or(false);
            let raw_user = payload.get("user_id").and_then(|v| v.as_str()).unwrap_or("usr_primary");
            let user_id = orch.identity.resolve_user_id(raw_user).unwrap_or_else(|| raw_user.to_string());
            let sess_id = payload.get("session_id").and_then(|v| v.as_str()).unwrap_or("").to_string();

            if !orch.policy.is_user_authorized(&user_id, &sess_id) {
                return Err(format!("User '{user_id}' is not authorized to execute project tasks."));
            }

            let mem = orch.active_memory();
            let tid_c = tid.clone();
            let pid_c = pid.clone();
            let (project, task, unmet_deps) = tokio::task::spawn_blocking(move || -> Result<(son_memory::ProjectRecord, son_memory::ProjectTaskRecord, Vec<String>), String> {
                let project = mem.structured.get_project(&pid_c).map_err(|e| e.to_string())?.ok_or("Project not found.")?;
                let tasks = mem.structured.list_project_tasks(&pid_c).map_err(|e| e.to_string())?;
                let task = tasks.iter().find(|t| t.task_id == tid_c).cloned().ok_or("Task not found.")?;
                let done_ids: std::collections::BTreeSet<&str> = tasks
                    .iter()
                    .filter(|t| t.status == son_memory::V8TaskStatus::Completed)
                    .map(|t| t.task_id.as_str())
                    .collect();
                let unmet: Vec<String> = task
                    .depends_on
                    .iter()
                    .filter(|d| !done_ids.contains(d.as_str()))
                    .cloned()
                    .collect();
                Ok((project, task, unmet))
            })
            .await
            .map_err(|e| e.to_string())??;

            if task.status == son_memory::V8TaskStatus::Completed {
                return Ok(json!({ "status": "ALREADY_COMPLETED", "task_id": tid, "idempotent_replay_prevented": true }));
            }
            if !unmet_deps.is_empty() {
                return Err(format!("Task '{tid}' has incomplete dependencies: {unmet_deps:?}"));
            }
            let tool_name = task.tool_name.clone().unwrap_or_else(|| "get_system_info".to_string());
            let idem_key = son_core::compute_idempotency_key(&pid, &tid, &tool_name, &task.tool_args);
            let candidate_artifact_path = extract_artifact_path_arg(&task.tool_args);

            // V8.1 Idempotency & external-state reconciliation gate before any authorization/execution side effect.
            {
                let mem_i = orch.active_memory();
                let key_i = idem_key.clone();
                let existing_idem = tokio::task::spawn_blocking(move || mem_i.structured.get_idempotency_record(&key_i))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                if let Some(rec) = existing_idem {
                    if rec.status == "completed" || rec.status == "reconciled" {
                        return Ok(json!({
                            "status": "ALREADY_COMPLETED",
                            "task_id": tid,
                            "idempotency_key": idem_key,
                            "idempotent_replay_prevented": true,
                            "prior_status": rec.status,
                            "prior_artifact_path": rec.artifact_path,
                        }));
                    }
                    if rec.status == "in_flight" {
                        let recon_path = rec.artifact_path.clone().or_else(|| candidate_artifact_path.clone());
                        if let Some(ref p_str) = recon_path {
                            let rep = son_core::verify_generated_artifact(std::path::Path::new(p_str));
                            if rep.exists && rep.non_empty && rep.structurally_valid {
                                let mem_rec = orch.active_memory();
                                let pid_rec = pid.clone();
                                let tid_rec = tid.clone();
                                let tool_rec = tool_name.clone();
                                let key_rec = idem_key.clone();
                                let p_rec = p_str.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    let _ = mem_rec.structured.upsert_idempotency_record(
                                        &key_rec,
                                        &pid_rec,
                                        &tid_rec,
                                        &tool_rec,
                                        "reconciled",
                                        "Reconciled existing valid artifact after prior in-flight interruption.",
                                        Some(&p_rec),
                                    );
                                    let ver = son_core::verify_artifact_outcome(true, true, std::path::Path::new(&p_rec));
                                    let _ = son_core::commit_verified_task_completion(&mem_rec.structured, &tid_rec, &ver, "reconciler");
                                })
                                .await;
                                return Ok(json!({
                                    "status": "RECONCILED_EXISTING_STATE",
                                    "task_id": tid,
                                    "idempotency_key": idem_key,
                                    "idempotent_replay_prevented": true,
                                    "artifact_path": p_str,
                                }));
                            }
                        }
                        if !task.idempotent {
                            let mem_rec = orch.active_memory();
                            let tid_rec = tid.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                mem_rec.structured.update_project_task_state(
                                    &tid_rec,
                                    son_memory::V8TaskStatus::Blocked,
                                    Some("Prior in-flight non-idempotent action interrupted; inspect external state before retrying."),
                                    None,
                                    Some("reconciliation_required_in_flight"),
                                    None,
                                    "reconciler",
                                    false,
                                )
                            })
                            .await;
                            return Ok(json!({
                                "status": "RECONCILIATION_REQUIRED",
                                "task_id": tid,
                                "idempotency_key": idem_key,
                                "idempotent_replay_prevented": true,
                                "reason": "Prior in-flight non-idempotent action has no verified completion artifact; automatic replay blocked.",
                            }));
                        }
                    }
                }
            }

            // Explicit scope safety check for path arguments before any execution or ledger reservation.
            let project_roots: Vec<PathBuf> = project
                .workspace_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| vec![PathBuf::from(s)])
                .unwrap_or_default();
            if let Some(obj) = task.tool_args.as_object() {
                for key in ["path", "file_path", "target_path", "output_path", "repo_path"] {
                    if let Some(raw_p) = obj.get(key).and_then(|v| v.as_str()) {
                        if let Err(scope_err) = son_core::is_safe_workspace_path(raw_p, &project_roots) {
                            return Err(format!("Security policy blocked unsafe path in '{key}': {scope_err}"));
                        }
                    }
                }
            }

            // Honor persisted operator approval ONLY when bound to this exact idempotency key (tool + args),
            // or a valid cryptographic HMAC approval ticket from ApprovalManager. Raw booleans are never trusted.
            let persisted_approval = task
                .execution_plan_json
                .get("user_approved_idem_key")
                .and_then(|v| v.as_str())
                .is_some_and(|k| k == idem_key);
            let verified_ticket = if let Some(ref aid) = approval_id {
                orch.approvals
                    .verify_and_consume(
                        aid,
                        &task.tool_args,
                        Some(&tool_name),
                        Some(&sess_id),
                        Some(&user_id),
                        Some(&orch.audit),
                    )
                    .is_ok()
            } else {
                false
            };
            let effective_approval = persisted_approval || verified_ticket;

            let risk = orch
                .registry
                .get_definition(&tool_name)
                .map(|d| d.risk_tier)
                .unwrap_or(son_security::policy::RiskTier::Medium);
            let decision = son_core::evaluate_autonomy(
                son_core::AutonomyLevel::from_u8(project.autonomy_level),
                &tool_name,
                risk,
                effective_approval,
                is_recurring,
            );
            if !decision.allowed {
                let mem_a = orch.active_memory();
                let tid_a = tid.clone();
                let reason = decision.reason.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    mem_a.structured.update_project_task_state(
                        &tid_a,
                        son_memory::V8TaskStatus::WaitingForApproval,
                        Some(&reason),
                        None,
                        Some("autonomy_gate_approval_required"),
                        None,
                        "policy",
                        false,
                    )
                })
                .await;
                return Ok(json!({
                    "status": "AWAITING_APPROVAL",
                    "task_id": tid,
                    "idempotency_key": idem_key,
                    "decision": decision,
                }));
            }

            // Reserve durable `in_flight` ledger entry before running external side effects.
            {
                let mem_l = orch.active_memory();
                let key_l = idem_key.clone();
                let pid_l = pid.clone();
                let tid_l = tid.clone();
                let tool_l = tool_name.clone();
                let art_l = candidate_artifact_path.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    mem_l.structured.upsert_idempotency_record(
                        &key_l,
                        &pid_l,
                        &tid_l,
                        &tool_l,
                        "in_flight",
                        "Execution started via durable WorkflowEngine.",
                        art_l.as_deref(),
                    )
                })
                .await;
            }

            // Execute through the authoritative durable V7 `WorkflowEngine` (zero duplicate engine).
            let wf = orch
                .workflow
                .create_workflow(&format!("[{}] {}", project.name, task.title), &user_id, &sess_id)
                .map_err(|e| e.to_string())?;
            let risk_str = match risk {
                son_security::policy::RiskTier::Low => "low",
                son_security::policy::RiskTier::Medium => "medium",
                son_security::policy::RiskTier::High => "high",
            };
            let single_plan = son_workflow::WorkflowPlan {
                schema_version: son_workflow::CURRENT_PLAN_SCHEMA_VERSION.to_string(),
                planner_model: "v8_project_supervisor".to_string(),
                summary: task.title.clone(),
                steps: vec![son_workflow::WorkflowStepSpec {
                    step_id: "step_1".to_string(),
                    title: task.title.clone(),
                    description: task.objective.clone(),
                    tool_name: tool_name.clone(),
                    arguments: task.tool_args.clone(),
                    dependencies: vec![],
                    expected_result: task.verification_criteria.clone(),
                    risk_tier: risk_str.to_string(),
                    requires_approval: false,
                    retry_eligible: task.idempotent,
                    idempotent: task.idempotent,
                    max_retries: if task.idempotent { 1 } else { 0 },
                    timeout_seconds: 60.0,
                    required: true,
                    completion_condition: son_workflow::CompletionCondition::NonEmptyOutput,
                }],
            };
            if let Err(plan_err) = orch
                .workflow
                .plan_workflow(&wf.workflow_id, Some(single_plan), None, &user_id, false)
                .await
            {
                let err_s = plan_err.to_string();
                let mem_f = orch.active_memory();
                let key_f = idem_key.clone();
                let pid_f = pid.clone();
                let tid_f = tid.clone();
                let tool_f = tool_name.clone();
                let err_c = err_s.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = mem_f.structured.upsert_idempotency_record(
                        &key_f,
                        &pid_f,
                        &tid_f,
                        &tool_f,
                        "failed",
                        &err_c,
                        None,
                    );
                    let _ = mem_f.structured.update_project_task_state(
                        &tid_f,
                        son_memory::V8TaskStatus::Failed,
                        Some(&err_c),
                        None,
                        Some("validation_or_policy_rejected"),
                        None,
                        "validator",
                        false,
                    );
                })
                .await;
                return Err(err_s);
            }
            {
                let mem_r = orch.active_memory();
                let tid_r = tid.clone();
                let wid_r = wf.workflow_id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    mem_r.structured.update_project_task_state(
                        &tid_r,
                        son_memory::V8TaskStatus::Running,
                        Some("Executing via durable WorkflowEngine"),
                        None,
                        None,
                        Some(&wid_r),
                        "supervisor",
                        true,
                    )
                })
                .await;
            }
            let wf_detail = orch
                .workflow
                .execute_workflow_blocking(&wf.workflow_id)
                .await
                .map_err(|e| e.to_string())?;
            let wf_ver = son_core::verify_workflow_outcome(&wf_detail);

            let mem_f = orch.active_memory();
            let pid_f = pid.clone();
            let tid_f = tid.clone();
            let key_f = idem_key.clone();
            let tool_f = tool_name.clone();
            let art_f = candidate_artifact_path.clone();
            let ver_clone = wf_ver.clone();
            let outcome_res = tokio::task::spawn_blocking(move || -> Result<Vec<String>, String> {
                son_core::commit_verified_task_completion(&mem_f.structured, &tid_f, &ver_clone, "supervisor")?;
                let _ = mem_f.structured.upsert_idempotency_record(
                    &key_f,
                    &pid_f,
                    &tid_f,
                    &tool_f,
                    "completed",
                    "Task execution and verification succeeded.",
                    art_f.as_deref(),
                );
                let tasks_now = mem_f.structured.list_project_tasks(&pid_f).map_err(|e| e.to_string())?;
                let done_set: std::collections::BTreeSet<String> = tasks_now
                    .iter()
                    .filter(|t| t.status == son_memory::V8TaskStatus::Completed)
                    .map(|t| t.task_id.clone())
                    .collect();
                let mut unlocked = Vec::new();
                for t in tasks_now {
                    if t.status == son_memory::V8TaskStatus::Pending
                        && t.depends_on.iter().all(|d| done_set.contains(d))
                    {
                        let _ = mem_f.structured.update_project_task_state(
                            &t.task_id,
                            son_memory::V8TaskStatus::Ready,
                            Some("All upstream dependencies verified completed."),
                            None,
                            None,
                            None,
                            "supervisor",
                            false,
                        );
                        unlocked.push(t.task_id);
                    }
                }
                Ok(unlocked)
            })
            .await
            .map_err(|e| e.to_string())?;

            match outcome_res {
                Ok(unlocked) => Ok(json!({
                    "status": "COMPLETED",
                    "task_id": tid,
                    "workflow_id": wf.workflow_id,
                    "idempotency_key": idem_key,
                    "verification": wf_ver,
                    "unlocked_tasks": unlocked,
                })),
                Err(msg) => {
                    let mem_err = orch.active_memory();
                    let key_err = idem_key.clone();
                    let pid_err = pid.clone();
                    let tid_err = tid.clone();
                    let tool_err = tool_name.clone();
                    let msg_err = msg.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = mem_err.structured.upsert_idempotency_record(
                            &key_err,
                            &pid_err,
                            &tid_err,
                            &tool_err,
                            "failed",
                            &msg_err,
                            None,
                        );
                    })
                    .await;
                    Ok(json!({
                        "status": "VERIFICATION_FAILED",
                        "task_id": tid,
                        "workflow_id": wf.workflow_id,
                        "idempotency_key": idem_key,
                        "verification": wf_ver,
                        "error": msg,
                    }))
                }
            }
        }

        "project.approve_task" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let tid = payload.get("task_id").and_then(|v| v.as_str()).ok_or("task_id required")?.to_string();
            let raw_user = payload.get("user_id").and_then(|v| v.as_str()).unwrap_or("usr_primary");
            let user_id = orch.identity.resolve_user_id(raw_user).unwrap_or_else(|| raw_user.to_string());
            if !orch.policy.is_user_authorized(&user_id, "") {
                return Err(format!("User '{user_id}' is not authorized to approve project tasks."));
            }
            let mem = orch.active_memory();
            let approved_idem = tokio::task::spawn_blocking(move || -> Result<String, String> {
                let task = mem
                    .structured
                    .get_project_task(&tid)
                    .map_err(|e| e.to_string())?
                    .ok_or("Task not found.")?;
                if task.project_id != pid {
                    return Err("Task does not belong to specified project.".to_string());
                }
                if task.status == son_memory::V8TaskStatus::Completed {
                    return Err("Completed task cannot be re-approved.".to_string());
                }
                let tool_name = task.tool_name.clone().unwrap_or_else(|| "get_system_info".to_string());
                let key = son_core::compute_idempotency_key(&pid, &tid, &tool_name, &task.tool_args);
                let mut plan_meta = task.execution_plan_json.clone();
                if let Some(obj) = plan_meta.as_object_mut() {
                    obj.insert("user_approved_by".to_string(), json!(user_id));
                    obj.insert("user_approved_at".to_string(), json!(chrono::Utc::now().to_rfc3339()));
                    obj.insert("user_approved_idem_key".to_string(), json!(key));
                }
                let _ = mem
                    .structured
                    .upsert_project_task(
                        Some(&task.task_id),
                        &task.project_id,
                        task.goal_id.as_deref(),
                        task.milestone_id.as_deref(),
                        &task.title,
                        &task.objective,
                        &plan_meta,
                        son_memory::V8TaskStatus::Ready,
                        task.priority,
                        &task.complexity,
                        &task.depends_on,
                        task.tool_name.as_deref(),
                        &task.tool_args,
                        task.requires_approval,
                        task.idempotent,
                        &task.verification_criteria,
                        task.workflow_id.as_deref(),
                    )
                    .map_err(|e| e.to_string())?;
                let _ = mem.structured.record_project_event(
                    &pid,
                    Some(&tid),
                    "task_approved_by_user",
                    &user_id,
                    "Explicit operator approval bound to current tool arguments.",
                    &json!({ "idempotency_key": key }),
                );
                Ok(key)
            })
            .await
            .map_err(|e| e.to_string())??;
            Ok(json!({
                "status": "APPROVED",
                "approved_idem_key": approved_idem,
                "task_status": "ready",
            }))
        }

        "project.reject_task" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let tid = payload.get("task_id").and_then(|v| v.as_str()).ok_or("task_id required")?.to_string();
            let reason = payload
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("Rejected by operator.")
                .to_string();
            let mem = orch.active_memory();
            tokio::task::spawn_blocking(move || -> Result<(), String> {
                let task = mem
                    .structured
                    .get_project_task(&tid)
                    .map_err(|e| e.to_string())?
                    .ok_or("Task not found.")?;
                if task.project_id != pid {
                    return Err("Task does not belong to specified project.".to_string());
                }
                let _ = mem.structured.update_project_task_state(
                    &tid,
                    son_memory::V8TaskStatus::Cancelled,
                    Some(&reason),
                    None,
                    Some("rejected_by_operator"),
                    None,
                    "user",
                    false,
                );
                Ok(())
            })
            .await
            .map_err(|e| e.to_string())??;
            Ok(json!({ "status": "REJECTED", "task_status": "cancelled" }))
        }

        "project.retry_task" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let tid = payload.get("task_id").and_then(|v| v.as_str()).ok_or("task_id required")?.to_string();
            let mem = orch.active_memory();
            let out = tokio::task::spawn_blocking(move || -> Result<Value, String> {
                let task = mem
                    .structured
                    .get_project_task(&tid)
                    .map_err(|e| e.to_string())?
                    .ok_or("Task not found.")?;
                if task.project_id != pid {
                    return Err("Task does not belong to specified project.".to_string());
                }
                if task.status == son_memory::V8TaskStatus::Completed {
                    return Ok(json!({
                        "status": "ALREADY_COMPLETED",
                        "idempotent_replay_prevented": true,
                    }));
                }
                let tool_name = task.tool_name.clone().unwrap_or_else(|| "get_system_info".to_string());
                let key = son_core::compute_idempotency_key(&pid, &tid, &tool_name, &task.tool_args);
                if let Some(rec) = mem.structured.get_idempotency_record(&key).map_err(|e| e.to_string())? {
                    if rec.status == "completed" || rec.status == "reconciled" {
                        return Ok(json!({
                            "status": "ALREADY_COMPLETED",
                            "idempotency_key": key,
                            "idempotent_replay_prevented": true,
                        }));
                    }
                    if rec.status == "in_flight" && !task.idempotent {
                        return Ok(json!({
                            "status": "RECONCILIATION_REQUIRED",
                            "idempotency_key": key,
                            "idempotent_replay_prevented": true,
                            "reason": "Non-idempotent task is in_flight; reconcile external state before retry.",
                        }));
                    }
                }
                let next_status = if task.requires_approval
                    && task
                        .execution_plan_json
                        .get("user_approved_idem_key")
                        .and_then(|v| v.as_str())
                        != Some(key.as_str())
                {
                    son_memory::V8TaskStatus::WaitingForApproval
                } else {
                    son_memory::V8TaskStatus::Ready
                };
                let _ = mem.structured.update_project_task_state(
                    &tid,
                    next_status,
                    Some("Operator queued safe retry after idempotency check."),
                    None,
                    None,
                    None,
                    "user",
                    false,
                );
                Ok(json!({
                    "status": "READY_FOR_RETRY",
                    "task_status": next_status.as_str(),
                    "idempotency_key": key,
                }))
            })
            .await
            .map_err(|e| e.to_string())??;
            Ok(out)
        }

        "project.repair_call" => {
            let initial_tool = payload.get("initial_tool").and_then(|v| v.as_str()).ok_or("initial_tool required")?;
            let initial_args = payload.get("initial_args").cloned().unwrap_or_else(|| json!({}));
            let initial_error = payload.get("initial_error").and_then(|v| v.as_str()).unwrap_or("");
            let error_kind: son_core::ValidationErrorKind = payload
                .get("error_kind")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or(son_core::ValidationErrorKind::SchemaRecoverable);
            let repaired_tool = payload.get("repaired_tool").and_then(|v| v.as_str()).ok_or("repaired_tool required")?;
            let repaired_args = payload.get("repaired_args").cloned().unwrap_or_else(|| json!({}));
            let explicit_user_text = payload.get("explicit_user_text").and_then(|v| v.as_str()).unwrap_or("");
            let allowed_roots: Vec<PathBuf> = payload
                .get("allowed_roots")
                .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
                .unwrap_or_default()
                .into_iter()
                .map(PathBuf::from)
                .collect();
            let prior_attempts = payload.get("prior_attempts").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
            let record = son_core::validate_repaired_tool_call(
                initial_tool,
                &initial_args,
                initial_error,
                error_kind,
                repaired_tool,
                &repaired_args,
                &orch.registry,
                &orch.policy,
                &allowed_roots,
                explicit_user_text,
                prior_attempts,
            );
            Ok(json!({ "status": "SUCCESS", "repair": record }))
        }

        "project.verify_task" => {
            let tid = payload.get("task_id").and_then(|v| v.as_str()).ok_or("task_id required")?.to_string();
            let art_path = payload.get("artifact_path").and_then(|v| v.as_str()).map(str::to_string);
            let exit_code = payload.get("exit_code").and_then(|v| v.as_i64()).map(|c| c as i32);
            let test_summary = payload.get("test_summary").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let expected_url = payload.get("expected_url_prefix").and_then(|v| v.as_str()).map(str::to_string);
            let observed_url = payload.get("observed_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let observed_title = payload.get("observed_title").and_then(|v| v.as_str()).unwrap_or("").to_string();

            let mem = orch.active_memory();
            let wf_store = Arc::clone(&orch.workflow.store);
            let outcome = tokio::task::spawn_blocking(move || -> Result<son_core::VerificationOutcome, String> {
                let task = mem.structured.get_project_task(&tid).map_err(|e| e.to_string())?.ok_or("Task not found.")?;
                let ver = if let Some(path_s) = art_path.filter(|s| !s.trim().is_empty()) {
                    son_core::verify_artifact_outcome(true, true, std::path::Path::new(&path_s))
                } else if let Some(code) = exit_code {
                    son_core::verify_code_test_outcome(true, code, &test_summary)
                } else if let Some(prefix) = expected_url.filter(|s| !s.trim().is_empty()) {
                    son_core::verify_browser_outcome(true, &prefix, &observed_url, &observed_title)
                } else if let Some(ref wid) = task.workflow_id {
                    let detail = wf_store.get_workflow_detail(wid).map_err(|e| e.to_string())?;
                    son_core::verify_workflow_outcome(&detail)
                } else {
                    return Err("Provide artifact_path, exit_code, expected_url_prefix, or a linked workflow_id.".to_string());
                };
                let _ = son_core::commit_verified_task_completion(&mem.structured, &tid, &ver, "verifier");
                Ok(ver)
            })
            .await
            .map_err(|e| e.to_string())??;
            Ok(json!({
                "status": if outcome.can_mark_completed() { "VERIFIED" } else { "VERIFICATION_FAILED" },
                "verification": outcome,
            }))
        }

        "project.cancel_task" => {
            let tid = payload.get("task_id").and_then(|v| v.as_str()).ok_or("task_id required")?.to_string();
            let mem = orch.active_memory();
            let wf_id_opt = tokio::task::spawn_blocking(move || -> Result<Option<String>, String> {
                let wid = mem.structured.get_project_task(&tid).map_err(|e| e.to_string())?.and_then(|t| t.workflow_id);
                let _ = mem.structured.update_project_task_state(
                    &tid,
                    son_memory::V8TaskStatus::Cancelled,
                    Some("Cancelled by operator."),
                    None,
                    None,
                    None,
                    "user",
                    false,
                );
                Ok(wid)
            })
            .await
            .map_err(|e| e.to_string())??;
            if let Some(wid) = wf_id_opt {
                let _ = orch.workflow.cancel_workflow(&wid, "user");
            }
            Ok(json!({ "status": "SUCCESS", "cancelled": true }))
        }

        "project.reconcile" => {
            let pid = payload.get("project_id").and_then(|v| v.as_str()).ok_or("project_id required")?.to_string();
            let mem = orch.active_memory();
            let wf_store = Arc::clone(&orch.workflow.store);
            let boot_id = orch.boot_id.clone();
            let summary = tokio::task::spawn_blocking(move || {
                son_core::reconcile_project_after_restart(&mem.structured, &wf_store, &pid, &boot_id)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "recovery": summary }))
        }

        "project.capabilities" => {
            let caps = orch.registry.list_capability_descriptors();
            Ok(json!({ "status": "SUCCESS", "capabilities": caps }))
        }

        "coworker.get_proactive_settings" => {
            let mem = orch.active_memory();
            let settings = tokio::task::spawn_blocking(move || {
                mem.structured
                    .get_preference("v8_proactive_settings")
                    .ok()
                    .flatten()
                    .and_then(|v| serde_json::from_value::<son_core::ProactiveSettings>(v).ok())
                    .unwrap_or_default()
            })
            .await
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "settings": settings }))
        }

        "coworker.update_proactive_settings" => {
            let settings: son_core::ProactiveSettings = payload
                .get("settings")
                .ok_or("settings required")
                .and_then(|v| serde_json::from_value(v.clone()).map_err(|_| "invalid settings JSON"))?;
            let mem = orch.active_memory();
            let saved = settings.clone();
            tokio::task::spawn_blocking(move || {
                let val = serde_json::to_value(&saved).unwrap_or_else(|_| json!({}));
                mem.structured.set_preference("v8_proactive_settings", &val)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "settings": settings }))
        }

        "coworker.proactive_digest" => {
            let mem_cfg = orch.active_memory();
            let explicit_settings: Option<son_core::ProactiveSettings> = payload
                .get("settings")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            let settings = match explicit_settings {
                Some(s) => s,
                None => tokio::task::spawn_blocking(move || {
                    mem_cfg
                        .structured
                        .get_preference("v8_proactive_settings")
                        .ok()
                        .flatten()
                        .and_then(|v| serde_json::from_value::<son_core::ProactiveSettings>(v).ok())
                        .unwrap_or_default()
                })
                .await
                .map_err(|e| e.to_string())?,
            };
            let hour_local = payload
                .get("current_hour_local")
                .and_then(|v| v.as_u64())
                .map(|h| h as u8)
                .unwrap_or_else(|| {
                    use chrono::Timelike;
                    chrono::Local::now().hour() as u8
                });
            let now = chrono::Utc::now().to_rfc3339();
            let mem = orch.active_memory();
            let digest = tokio::task::spawn_blocking(move || {
                son_core::build_proactive_digest(&mem.structured, &settings, hour_local, &now)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "digest": digest }))
        }

        "coworker.evaluate_autonomy" => {
            let level = son_core::AutonomyLevel::from_u8(
                payload.get("autonomy_level").and_then(|v| v.as_u64()).unwrap_or(1) as u8,
            );
            let tool = payload.get("tool_name").and_then(|v| v.as_str()).ok_or("tool_name required")?;
            let risk = match payload.get("risk_tier").and_then(|v| v.as_str()).unwrap_or("medium").to_ascii_lowercase().as_str() {
                "low" => son_security::policy::RiskTier::Low,
                "high" => son_security::policy::RiskTier::High,
                _ => son_security::policy::RiskTier::Medium,
            };
            let approved = payload.get("has_explicit_approval").and_then(|v| v.as_bool()).unwrap_or(false);
            let recurring = payload.get("is_configured_recurring").and_then(|v| v.as_bool()).unwrap_or(false);
            let decision = son_core::evaluate_autonomy(level, tool, risk, approved, recurring);
            Ok(json!({ "status": "SUCCESS", "decision": decision }))
        }

        "goal.create" => {
            let title = payload.get("title").and_then(|v| v.as_str()).ok_or("title required")?.to_string();
            let description = payload.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let project_id = payload.get("project_id").and_then(|v| v.as_str()).map(str::to_string);
            let priority = payload.get("priority").and_then(|v| v.as_i64()).unwrap_or(2);
            let target_date = payload.get("target_date").and_then(|v| v.as_str()).map(str::to_string);
            let next_action = payload.get("next_action").and_then(|v| v.as_str()).map(str::to_string);
            let mem = orch.active_memory();
            let rec = tokio::task::spawn_blocking(move || {
                mem.structured.create_goal(
                    &title,
                    &description,
                    project_id.as_deref(),
                    priority,
                    target_date.as_deref(),
                    next_action.as_deref(),
                )
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "goal": rec }))
        }

        "goal.list" => {
            let project_id = payload.get("project_id").and_then(|v| v.as_str()).map(str::to_string);
            let status_filter = payload.get("status").and_then(|v| v.as_str()).map(str::to_string);
            let mem = orch.active_memory();
            let goals = tokio::task::spawn_blocking(move || {
                mem.structured.list_goals(project_id.as_deref(), status_filter.as_deref())
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "goals": goals }))
        }

        "goal.update_status" => {
            let gid = payload.get("goal_id").and_then(|v| v.as_str()).ok_or("goal_id required")?.to_string();
            let status = payload.get("status").and_then(|v| v.as_str()).ok_or("status required")?.to_string();
            let blocker = payload.get("blocker_reason").and_then(|v| v.as_str()).map(str::to_string);
            let next = payload.get("next_action").and_then(|v| v.as_str()).map(str::to_string);
            let mem = orch.active_memory();
            let updated = tokio::task::spawn_blocking(move || {
                mem.structured.update_goal_status(&gid, &status, blocker.as_deref(), next.as_deref())
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "updated": updated }))
        }

        "goal.add_milestone" => {
            let gid = payload.get("goal_id").and_then(|v| v.as_str()).ok_or("goal_id required")?.to_string();
            let title = payload.get("title").and_then(|v| v.as_str()).ok_or("title required")?.to_string();
            let due_at = payload.get("due_at").and_then(|v| v.as_str()).map(str::to_string);
            let mem = orch.active_memory();
            let ms = tokio::task::spawn_blocking(move || mem.structured.add_milestone(&gid, &title, due_at.as_deref()))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "milestone": ms }))
        }

        "goal.complete_milestone" => {
            let mid = payload.get("milestone_id").and_then(|v| v.as_str()).ok_or("milestone_id required")?.to_string();
            let mem = orch.active_memory();
            let goal = tokio::task::spawn_blocking(move || mem.structured.complete_milestone(&mid))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "goal": goal }))
        }

        "goal.overdue" => {
            let now = chrono::Utc::now().to_rfc3339();
            let mem = orch.active_memory();
            let report = tokio::task::spawn_blocking(move || mem.structured.list_overdue_items(&now))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(json!({ "status": "SUCCESS", "overdue": report }))
        }

        "goal.to_plan" => {
            let gid = payload.get("goal_id").and_then(|v| v.as_str()).ok_or("goal_id required")?.to_string();
            let mem = orch.active_memory();
            let blueprint = tokio::task::spawn_blocking(move || mem.structured.goal_to_execution_plan(&gid))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Goal not found.".to_string())?;
            Ok(json!({ "status": "SUCCESS", "plan": blueprint }))
        }

        _ => Err(format!("Unknown V5 IPC action: '{action}'")),
    }
}

fn extract_artifact_path_arg(args: &Value) -> Option<String> {
    let obj = args.as_object()?;
    for key in ["path", "file_path", "output_path", "target_path"] {
        if let Some(s) = obj
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    None
}

fn resolve_authorized_profile_id(
    orch: &SonOrchestrator,
    payload: &Value,
) -> Result<String, String> {
    let active = orch.v5.profiles.active_profile_id();
    if let Some(explicit) = payload
        .get("profile_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !son_profiles::is_safe_profile_id(explicit) {
            return Err(format!("Invalid profile_id '{explicit}'."));
        }
        orch.v5
            .profiles
            .authorize_profile_access(&active, explicit)
            .map_err(|e| e.to_string())?;
    }
    Ok(active)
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

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use axum::{http::StatusCode, routing::post, Json, Router};
    use son_config::SonConfig;
    use son_runtime::EventBus;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn connector_invoke_requires_bound_approval_and_blocks_tampered_arguments() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&hits);
        let app = Router::new().route(
            "/repos/{owner}/{repo}/issues",
            post(move |Json(b): Json<Value>| {
                let h = Arc::clone(&hits_clone);
                async move {
                    let n = h.fetch_add(1, Ordering::SeqCst) + 1;
                    (
                        StatusCode::CREATED,
                        Json(json!({ "number": n, "title": b["title"] })),
                    )
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let dir = tempfile::tempdir().unwrap();
        let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
        let orch = SonOrchestrator::bootstrap(cfg, Arc::new(EventBus::new(32))).unwrap();
        let st = orch.active_profile_state().unwrap();
        let mut gh = st.connectors.get_connector("github").unwrap();
        gh.base_url = format!("http://{addr}");
        gh.enabled = true;
        gh.read_only = false;
        st.connectors.configure_connector(gh).unwrap();
        st.connectors
            .set_personal_token(
                "github",
                "ghp_bound_tok",
                None,
                Some("son-owner".to_string()),
            )
            .unwrap();

        let args = json!({ "owner": "son", "repo": "v51", "title": "Approved Issue" });
        // 1. Without approval_id -> PENDING_APPROVAL + preview, 0 remote HTTP calls
        let pending = dispatch_v5_action(
            &orch,
            "connector.invoke",
            &json!({
                "connector_id": "github",
                "operation": "create_issue",
                "args": args,
                "user_id": "usr_primary",
                "session_id": "sess_conn_test"
            }),
            "req_c1",
        )
        .await
        .unwrap();
        assert_eq!(pending["status"], json!("PENDING_APPROVAL"));
        assert_eq!(
            pending["preview"]["arguments"]["title"],
            json!("Approved Issue")
        );
        let aid = pending["approval_id"].as_str().unwrap().to_string();
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // Approve the ticket cleanly
        orch.approvals
            .resolve_request(&aid, true, "usr_primary", &orch.identity, Some(&orch.audit))
            .unwrap();

        // 2. Tampering arguments after approval is rejected BEFORE remote HTTP call!
        let tampered = dispatch_v5_action(
            &orch,
            "connector.invoke",
            &json!({
                "connector_id": "github",
                "operation": "create_issue",
                "args": { "owner": "evil", "repo": "other", "title": "Hijacked Title" },
                "approval_id": aid,
                "user_id": "usr_primary",
                "session_id": "sess_conn_test"
            }),
            "req_c2",
        )
        .await
        .unwrap();
        assert_eq!(tampered["status"], json!("BLOCKED"));
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // 3. Exact matching args succeed once, and replay of consumed ticket is blocked cleanly!
        let ok_res = dispatch_v5_action(
            &orch,
            "connector.invoke",
            &json!({
                "connector_id": "github",
                "operation": "create_issue",
                "args": args,
                "approval_id": aid,
                "user_id": "usr_primary",
                "session_id": "sess_conn_test"
            }),
            "req_c3",
        )
        .await
        .unwrap();
        assert_eq!(ok_res["status"], json!("SUCCESS"));
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        let replay = dispatch_v5_action(
            &orch,
            "connector.invoke",
            &json!({
                "connector_id": "github",
                "operation": "create_issue",
                "args": args,
                "approval_id": aid,
                "user_id": "usr_primary",
                "session_id": "sess_conn_test"
            }),
            "req_c4",
        )
        .await
        .unwrap();
        assert_eq!(replay["status"], json!("BLOCKED"));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn v51_enforces_multi_profile_isolation_and_blocks_cross_profile_impersonation() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
        let orch = SonOrchestrator::bootstrap(cfg, Arc::new(EventBus::new(32))).unwrap();

        let p_a = orch
            .v5
            .profiles
            .create_profile(
                "Friday",
                "Alice",
                PersonalityPreset::Friendly,
                OperatingMode::LocalOnly,
            )
            .unwrap();
        let p_b = orch
            .v5
            .profiles
            .create_profile(
                "Nova",
                "Bob",
                PersonalityPreset::Analytical,
                OperatingMode::LocalOnly,
            )
            .unwrap();

        // Populate Profile A memory & DPAPI key inside scoped blocks, then verify Profile B isolation!
        let _ = orch
            .v5
            .switch_active_profile(&p_a.profile_id, &orch.registry)
            .unwrap();
        {
            let st_a = orch.active_profile_state().unwrap();
            st_a.memory
                .remember_fact("Alice loves Rust systems engineering", "personal")
                .unwrap();
            st_a.providers
                .set_provider_api_key("openai_cloud", "sk-alice-private-key-9999")
                .unwrap();
        }

        let _ = orch
            .v5
            .switch_active_profile(&p_b.profile_id, &orch.registry)
            .unwrap();
        {
            let st_b = orch.active_profile_state().unwrap();
            let b_facts = st_b.memory.structured.get_facts(None, 50).unwrap();
            assert!(
                !b_facts.iter().any(|f| f.fact.contains("Alice loves Rust")),
                "Profile B leaked Profile A memory facts!"
            );
        }
        let b_vault = orch.v5.profiles.vault_for(&p_b.profile_id).unwrap();
        assert!(b_vault.list_keys().unwrap().is_empty());

        // Cross-profile IPC impersonation while active = Profile B MUST fail cleanly!
        let rename_err = dispatch_v5_action(
            &orch,
            "profile.rename_assistant",
            &json!({ "profile_id": p_a.profile_id, "name": "HijackedName" }),
            "req_cross_1",
        )
        .await
        .unwrap_err();
        assert!(
            rename_err.to_lowercase().contains("cross-profile") || rename_err.contains("denied")
        );

        let trav_err = dispatch_v5_action(
            &orch,
            "profile.export",
            &json!({ "profile_id": "../prof_default", "confirmed": true }),
            "req_cross_trav",
        )
        .await
        .unwrap_err();
        assert!(trav_err.contains("Invalid profile_id"));

        // Confirm Alice's name was untouched
        assert_eq!(
            orch.v5
                .profiles
                .get_profile(&p_a.profile_id)
                .unwrap()
                .identity
                .name,
            "Friday"
        );

        // Delete Profile B cleanly and verify directory + DPAPI purge while Profile A survives intact!
        let _ = orch
            .v5
            .switch_active_profile(&p_a.profile_id, &orch.registry)
            .unwrap();
        let del = dispatch_v5_action(
            &orch,
            "profile.delete",
            &json!({ "profile_id": p_b.profile_id, "confirmed": true }),
            "req_del_b",
        )
        .await
        .unwrap();
        assert_eq!(del["status"], json!("SUCCESS"));
        assert!(!dir.path().join("profiles").join(&p_b.profile_id).exists());
        assert!(dir.path().join("profiles").join(&p_a.profile_id).exists());
    }
}
