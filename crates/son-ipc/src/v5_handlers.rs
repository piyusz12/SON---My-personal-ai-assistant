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
            let workspace_path = payload.get("workspace_path").and_then(|v| v.as_str()).map(str::to_string);
            let priority = payload.get("priority").and_then(|v| v.as_i64()).unwrap_or(2);
            let tags: Vec<String> = payload
                .get("tags")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let mem = orch.active_memory();
            let rec = tokio::task::spawn_blocking(move || {
                mem.structured.create_project(&name, &description, workspace_path.as_deref(), priority, &tags)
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
