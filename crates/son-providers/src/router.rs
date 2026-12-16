//! Multi-provider router, BYOK DPAPI credential management, explicit fallback, privacy gates,
//! circuit breakers, and per-task model routing (`Phase 3`, `Phase 5`, `Phase 12`).

use crate::adapters::{build_adapter, secret_key_for_provider};
use crate::provider::ProviderError;
use crate::types::{
    CloudPrivacyPreview, ProviderConfig, ProviderHealthReport, ProviderKind, ProviderModelInfo,
    StreamEvent, TaskRole, UnifiedChatRequest, UnifiedChatResponse,
};
use crate::usage::{compute_verified_cost_usd, UsageLedgerSnapshot, UsageTracker};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use son_profiles::{OperatingMode, PrivacySettings};
use son_runtime::{CircuitBreakerConfig, CircuitBreakerRegistry};
use son_telemetry::{scrub_context_untruncated, scrub_json_value};
use son_windows::DpapiSecretVault;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Persisted non-secret catalog of configured providers and task role routing for a single user profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProvidersCatalog {
    pub active_provider_id: String,
    pub task_routing: BTreeMap<TaskRole, String>,
    pub providers: Vec<ProviderConfig>,
}

impl Default for ProvidersCatalog {
    fn default() -> Self {
        let ollama = ProviderConfig {
            task_models: crate::types::default_ollama_task_models(),
            ..ProviderConfig::default()
        };
        Self {
            active_provider_id: "ollama_local".to_string(),
            task_routing: BTreeMap::new(),
            providers: vec![ollama],
        }
    }
}

/// Summary view of a configured provider safe for UI / IPC responses (never contains API keys).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderSummary {
    #[serde(flatten)]
    pub config: ProviderConfig,
    pub is_local: bool,
    pub has_api_key: bool,
}

/// Profile-scoped multi-provider router governing credentialed local & cloud inference.
#[derive(Debug)]
pub struct ProviderRouter {
    catalog_path: PathBuf,
    vault: Arc<DpapiSecretVault>,
    catalog: Mutex<ProvidersCatalog>,
    usage: Arc<UsageTracker>,
    breakers: CircuitBreakerRegistry,
}

impl ProviderRouter {
    /// Opens (or initializes) a profile-scoped `ProviderRouter` using its own DPAPI vault and usage ledger.
    pub fn open(profile_root: &Path, vault: Arc<DpapiSecretVault>) -> Self {
        let dir = profile_root.join("providers");
        let _ = fs::create_dir_all(&dir);
        let catalog_path = dir.join("providers.json");
        let ledger_path = dir.join("usage_ledger.json");

        let mut catalog = if catalog_path.is_file() {
            fs::read_to_string(&catalog_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<ProvidersCatalog>(&raw).ok())
                .unwrap_or_default()
        } else {
            let def = ProvidersCatalog::default();
            persist_catalog(&catalog_path, &def);
            def
        };

        if catalog.providers.is_empty() {
            catalog.providers.push(ProviderConfig {
                task_models: crate::types::default_ollama_task_models(),
                ..ProviderConfig::default()
            });
        }
        if !catalog
            .providers
            .iter()
            .any(|p| p.provider_id == catalog.active_provider_id)
        {
            catalog.active_provider_id = catalog.providers[0].provider_id.clone();
        }
        if migrate_legacy_ollama_providers(&mut catalog) {
            persist_catalog(&catalog_path, &catalog);
        }

        let breakers = CircuitBreakerRegistry::new();
        for p in &catalog.providers {
            breakers.configure(
                format!("provider:{}", p.provider_id),
                CircuitBreakerConfig {
                    failure_threshold: 3,
                    cooldown_ms: 15_000,
                    half_open_max_probes: 2,
                },
            );
        }

        Self {
            catalog_path,
            vault,
            catalog: Mutex::new(catalog),
            usage: Arc::new(UsageTracker::open(ledger_path)),
            breakers,
        }
    }

    pub fn usage_tracker(&self) -> Arc<UsageTracker> {
        Arc::clone(&self.usage)
    }

    pub fn usage_snapshot(&self) -> UsageLedgerSnapshot {
        self.usage.snapshot()
    }

    pub fn active_provider_id(&self) -> String {
        self.catalog.lock().active_provider_id.clone()
    }

    pub fn task_routing_map(&self) -> BTreeMap<TaskRole, String> {
        self.catalog.lock().task_routing.clone()
    }

    pub fn list_providers(&self) -> Vec<ProviderSummary> {
        let guard = self.catalog.lock();
        guard
            .providers
            .iter()
            .map(|cfg| {
                let is_local = is_config_local(cfg);
                let key_name = secret_key_for_provider(&cfg.provider_id);
                let has_key = self
                    .vault
                    .get_secret(&key_name)
                    .ok()
                    .flatten()
                    .is_some_and(|s| !s.trim().is_empty());
                ProviderSummary {
                    config: cfg.clone(),
                    is_local,
                    has_api_key: has_key,
                }
            })
            .collect()
    }

    pub fn get_provider_config(&self, provider_id: &str) -> Option<ProviderConfig> {
        self.catalog
            .lock()
            .providers
            .iter()
            .find(|p| p.provider_id == provider_id)
            .cloned()
    }

    /// Creates or updates a provider config and optionally stores its BYOK secret in DPAPI vault.
    pub fn upsert_provider(
        &self,
        mut cfg: ProviderConfig,
        api_key: Option<&str>,
    ) -> Result<ProviderSummary, ProviderError> {
        if cfg.provider_id.trim().is_empty() {
            return Err(ProviderError::Unavailable(
                "provider_id cannot be empty".to_string(),
            ));
        }
        if cfg.base_url.as_deref().unwrap_or("").trim().is_empty() {
            cfg.base_url = cfg.kind.default_base_url().map(str::to_string);
        }

        if let Some(raw_key) = api_key {
            let trimmed = raw_key.trim();
            let secret_name = secret_key_for_provider(&cfg.provider_id);
            if !trimmed.is_empty() {
                self.vault.set_secret(&secret_name, trimmed).map_err(|e| {
                    ProviderError::InvalidCredentials {
                        provider: cfg.provider_id.clone(),
                        reason: format!("DPAPI vault storage failed: {e}"),
                    }
                })?;
            }
        }

        {
            let mut guard = self.catalog.lock();
            if cfg.is_primary {
                for existing in &mut guard.providers {
                    existing.is_primary = false;
                }
                guard.active_provider_id = cfg.provider_id.clone();
            }
            if let Some(slot) = guard
                .providers
                .iter_mut()
                .find(|p| p.provider_id == cfg.provider_id)
            {
                *slot = cfg.clone();
            } else {
                guard.providers.push(cfg.clone());
            }
            guard.providers.sort_by_key(|p| p.priority);
            persist_catalog(&self.catalog_path, &guard);
        }

        self.breakers.configure(
            format!("provider:{}", cfg.provider_id),
            CircuitBreakerConfig {
                failure_threshold: 3,
                cooldown_ms: 15_000,
                half_open_max_probes: 2,
            },
        );
        tracing::info!(provider_id = %cfg.provider_id, kind = cfg.kind.as_str(), "Saved AI provider configuration");

        Ok(self
            .list_providers()
            .into_iter()
            .find(|p| p.config.provider_id == cfg.provider_id)
            .unwrap_or(ProviderSummary {
                is_local: is_config_local(&cfg),
                has_api_key: self.has_api_key(&cfg.provider_id),
                config: cfg,
            }))
    }

    pub fn set_active_provider(&self, provider_id: &str) -> Result<(), ProviderError> {
        let mut guard = self.catalog.lock();
        if !guard.providers.iter().any(|p| p.provider_id == provider_id) {
            return Err(ProviderError::Unavailable(provider_id.to_string()));
        }
        guard.active_provider_id = provider_id.to_string();
        for p in &mut guard.providers {
            p.is_primary = p.provider_id == provider_id;
        }
        persist_catalog(&self.catalog_path, &guard);
        Ok(())
    }

    pub fn set_task_route(
        &self,
        role: TaskRole,
        provider_id: Option<String>,
        model_override: Option<String>,
    ) -> Result<(), ProviderError> {
        let mut guard = self.catalog.lock();
        match provider_id {
            Some(pid) => {
                let target = guard
                    .providers
                    .iter_mut()
                    .find(|p| p.provider_id == pid)
                    .ok_or_else(|| ProviderError::Unavailable(pid.clone()))?;
                if let Some(m) = model_override {
                    if !m.trim().is_empty() {
                        target.task_models.insert(role, m);
                    } else {
                        target.task_models.remove(&role);
                    }
                }
                guard.task_routing.insert(role, pid);
            }
            None => {
                guard.task_routing.remove(&role);
            }
        }
        persist_catalog(&self.catalog_path, &guard);
        Ok(())
    }

    pub fn set_provider_api_key(
        &self,
        provider_id: &str,
        api_key: &str,
    ) -> Result<(), ProviderError> {
        let secret_name = secret_key_for_provider(provider_id);
        self.vault
            .set_secret(&secret_name, api_key.trim())
            .map_err(|e| ProviderError::InvalidCredentials {
                provider: provider_id.to_string(),
                reason: format!("DPAPI vault storage failed: {e}"),
            })
    }

    pub fn clear_provider_api_key(&self, provider_id: &str) -> Result<bool, ProviderError> {
        let secret_name = secret_key_for_provider(provider_id);
        self.vault
            .delete_secret(&secret_name)
            .map_err(|e| ProviderError::InvalidCredentials {
                provider: provider_id.to_string(),
                reason: format!("DPAPI vault deletion failed: {e}"),
            })
    }

    pub fn has_api_key(&self, provider_id: &str) -> bool {
        let secret_name = secret_key_for_provider(provider_id);
        self.vault
            .get_secret(&secret_name)
            .ok()
            .flatten()
            .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn remove_provider(&self, provider_id: &str) -> Result<(), ProviderError> {
        let mut guard = self.catalog.lock();
        let before = guard.providers.len();
        guard.providers.retain(|p| p.provider_id != provider_id);
        if guard.providers.len() == before {
            return Err(ProviderError::Unavailable(provider_id.to_string()));
        }
        guard.task_routing.retain(|_, v| v != provider_id);
        if guard.providers.is_empty() {
            guard.providers.push(ProviderConfig::default());
        }
        if guard.active_provider_id == provider_id {
            guard.active_provider_id = guard.providers[0].provider_id.clone();
            guard.providers[0].is_primary = true;
        }
        persist_catalog(&self.catalog_path, &guard);
        let _ = self.clear_provider_api_key(provider_id);
        Ok(())
    }

    pub async fn test_provider_connection(
        &self,
        provider_id: &str,
        cancel: &CancellationToken,
    ) -> ProviderHealthReport {
        let Some(cfg) = self.get_provider_config(provider_id) else {
            return ProviderHealthReport {
                provider_id: provider_id.to_string(),
                kind: ProviderKind::Ollama,
                is_local: false,
                healthy: false,
                reachable: false,
                credentials_present: false,
                models_discovered: 0,
                latency_ms: 0.0,
                message: format!("Provider '{provider_id}' not found."),
            };
        };
        let is_local = is_config_local(&cfg);
        let adapter = match build_adapter(&cfg, Some(&self.vault)) {
            Ok(a) => a,
            Err(e) => {
                return ProviderHealthReport {
                    provider_id: cfg.provider_id,
                    kind: cfg.kind,
                    is_local,
                    healthy: false,
                    reachable: false,
                    credentials_present: self.has_api_key(provider_id),
                    models_discovered: 0,
                    latency_ms: 0.0,
                    message: e.to_string(),
                };
            }
        };
        adapter
            .check_health(cancel)
            .await
            .unwrap_or_else(|e| ProviderHealthReport {
                provider_id: provider_id.to_string(),
                kind: cfg.kind,
                is_local,
                healthy: false,
                reachable: false,
                credentials_present: self.has_api_key(provider_id),
                models_discovered: 0,
                latency_ms: 0.0,
                message: e.to_string(),
            })
    }

    pub async fn list_provider_models(
        &self,
        provider_id: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<ProviderModelInfo>, ProviderError> {
        let cfg = self
            .get_provider_config(provider_id)
            .ok_or_else(|| ProviderError::Unavailable(provider_id.to_string()))?;
        let adapter = build_adapter(&cfg, Some(&self.vault))?;
        adapter.list_models(cancel).await
    }

    /// Generates an explicit cloud privacy preview before sending user payloads outside the PC.
    pub fn build_privacy_preview(
        &self,
        cfg: &ProviderConfig,
        model: &str,
        req: &UnifiedChatRequest,
        privacy: &PrivacySettings,
    ) -> CloudPrivacyPreview {
        let is_local = is_config_local(cfg);
        let requires_confirmation =
            !is_local && privacy.confirm_before_cloud && !req.cloud_confirmed;
        let redaction = !is_local && privacy.redact_sensitive_context;
        let summary = if is_local {
            format!(
                "Local inference via {} ({model}). No data leaves your PC.",
                cfg.display_name
            )
        } else {
            format!(
                "Sending request to {} ({model}). Conversation: yes, Memory: {}, Files: {}, Images: {}, PII Redaction: {}.",
                cfg.display_name,
                if req.uses_profile_memory && privacy.allow_cloud_memory { "yes" } else { "no" },
                if req.has_file_attachments && privacy.allow_cloud_files { "yes" } else { "no" },
                if req.has_image_attachments && privacy.allow_cloud_images { "yes" } else { "no" },
                if redaction { "on" } else { "off" },
            )
        };
        CloudPrivacyPreview {
            requires_confirmation,
            target_provider_id: cfg.provider_id.clone(),
            target_provider_name: cfg.display_name.clone(),
            target_model: model.to_string(),
            is_local,
            will_send_conversation: true,
            will_send_memory: !is_local && req.uses_profile_memory && privacy.allow_cloud_memory,
            will_send_files: !is_local && req.has_file_attachments && privacy.allow_cloud_files,
            will_send_images: !is_local && req.has_image_attachments && privacy.allow_cloud_images,
            redaction_applied: redaction,
            summary,
        }
    }

    /// Routes an inference request according to `OperatingMode`, `TaskRole`, `PrivacySettings`,
    /// budget limits, circuit breakers, and explicit (never silent) fallback policy.
    pub async fn execute(
        &self,
        req: &UnifiedChatRequest,
        op_mode: OperatingMode,
        privacy: &PrivacySettings,
        explicit_provider_id: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<UnifiedChatResponse, ProviderError> {
        let primary_cfg =
            self.resolve_primary_config(req.task_role, explicit_provider_id, op_mode)?;
        match self
            .execute_single(&primary_cfg, req, op_mode, privacy, false, cancel)
            .await
        {
            Ok(resp) => Ok(resp),
            Err(primary_err) => {
                let can_fallback = primary_err.is_fallback_eligible()
                    && primary_cfg.allow_explicit_fallback
                    && primary_cfg.fallback_provider_id.is_some();

                if !can_fallback {
                    return Err(primary_err);
                }

                let fb_id = primary_cfg
                    .fallback_provider_id
                    .as_deref()
                    .unwrap_or_default();
                let fb_cfg = self.get_provider_config(fb_id).ok_or(primary_err)?;

                tracing::warn!(
                    primary = %primary_cfg.provider_id,
                    fallback = %fb_cfg.provider_id,
                    "Executing user-configured explicit fallback provider"
                );
                self.execute_single(&fb_cfg, req, op_mode, privacy, true, cancel)
                    .await
            }
        }
    }

    /// Streams an inference request with identical privacy, budget, circuit-breaker, and
    /// pre-output-only explicit fallback guarantees.
    pub async fn stream_execute(
        &self,
        req: &UnifiedChatRequest,
        op_mode: OperatingMode,
        privacy: &PrivacySettings,
        explicit_provider_id: Option<&str>,
        tx: mpsc::Sender<StreamEvent>,
        cancel: &CancellationToken,
    ) -> Result<UnifiedChatResponse, ProviderError> {
        let primary_cfg =
            self.resolve_primary_config(req.task_role, explicit_provider_id, op_mode)?;
        let emitted = Arc::new(AtomicBool::new(false));
        match self
            .stream_execute_single(
                &primary_cfg,
                req,
                op_mode,
                privacy,
                false,
                tx.clone(),
                Arc::clone(&emitted),
                cancel,
            )
            .await
        {
            Ok(resp) => Ok(resp),
            Err(primary_err) => {
                let can_fallback = !emitted.load(Ordering::Acquire)
                    && primary_err.is_fallback_eligible()
                    && primary_cfg.allow_explicit_fallback
                    && primary_cfg.fallback_provider_id.is_some();

                if !can_fallback {
                    return Err(primary_err);
                }

                let fb_id = primary_cfg
                    .fallback_provider_id
                    .as_deref()
                    .unwrap_or_default();
                let fb_cfg = self.get_provider_config(fb_id).ok_or(primary_err)?;

                tracing::warn!(
                    primary = %primary_cfg.provider_id,
                    fallback = %fb_cfg.provider_id,
                    "Streaming via user-configured explicit fallback provider (no output emitted yet)"
                );
                self.stream_execute_single(
                    &fb_cfg, req, op_mode, privacy, true, tx, emitted, cancel,
                )
                .await
            }
        }
    }

    pub async fn embed_with_routing(
        &self,
        model_override: Option<&str>,
        text: &str,
        op_mode: OperatingMode,
        privacy: &PrivacySettings,
        cancel: &CancellationToken,
    ) -> Result<Vec<f32>, ProviderError> {
        let cfg = self.resolve_primary_config(TaskRole::Embedding, None, op_mode)?;
        let is_local = is_config_local(&cfg);
        if op_mode == OperatingMode::LocalOnly && !is_local {
            return Err(ProviderError::BlockedByLocalOnlyMode(cfg.provider_id));
        }
        if !is_local && !privacy.allow_cloud_conversations {
            return Err(ProviderError::BlockedByPrivacyPolicy {
                provider: cfg.provider_id,
                category: "cloud embeddings".to_string(),
            });
        }
        let adapter = build_adapter(&cfg, Some(&self.vault))?;
        let model = model_override
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or_else(|| cfg.task_models.get(&TaskRole::Embedding).cloned())
            .unwrap_or_else(|| cfg.default_model.clone());
        adapter.embed(&model, text, cancel).await
    }

    fn resolve_primary_config(
        &self,
        role: TaskRole,
        explicit_provider_id: Option<&str>,
        op_mode: OperatingMode,
    ) -> Result<ProviderConfig, ProviderError> {
        let guard = self.catalog.lock();
        if let Some(pid) = explicit_provider_id.filter(|s| !s.trim().is_empty()) {
            return guard
                .providers
                .iter()
                .find(|p| p.provider_id == pid)
                .cloned()
                .ok_or_else(|| ProviderError::Unavailable(pid.to_string()));
        }
        if let Some(pid) = guard.task_routing.get(&role) {
            if let Some(cfg) = guard
                .providers
                .iter()
                .find(|p| p.provider_id == *pid && p.enabled)
            {
                return Ok(cfg.clone());
            }
        }
        if let Some(cfg) = guard
            .providers
            .iter()
            .find(|p| p.provider_id == guard.active_provider_id && p.enabled)
        {
            return Ok(cfg.clone());
        }
        if op_mode == OperatingMode::LocalOnly {
            if let Some(cfg) = guard
                .providers
                .iter()
                .find(|p| p.enabled && is_config_local(p))
            {
                return Ok(cfg.clone());
            }
        }
        guard
            .providers
            .iter()
            .find(|p| p.enabled)
            .cloned()
            .ok_or_else(|| ProviderError::Unavailable("No enabled AI provider".to_string()))
    }

    fn prepare_execution(
        &self,
        cfg: &ProviderConfig,
        req: &UnifiedChatRequest,
        op_mode: OperatingMode,
        privacy: &PrivacySettings,
    ) -> Result<
        (
            Arc<dyn crate::AIProvider>,
            UnifiedChatRequest,
            CloudPrivacyPreview,
            String,
        ),
        ProviderError,
    > {
        let is_local = is_config_local(cfg);
        if op_mode == OperatingMode::LocalOnly && !is_local {
            return Err(ProviderError::BlockedByLocalOnlyMode(
                cfg.provider_id.clone(),
            ));
        }

        let target_model = if !req.model.trim().is_empty() {
            req.model.clone()
        } else if let Some(role_model) = cfg.task_models.get(&req.task_role) {
            role_model.clone()
        } else {
            cfg.default_model.clone()
        };

        let preview = self.build_privacy_preview(cfg, &target_model, req, privacy);
        if !is_local {
            if !privacy.allow_cloud_conversations {
                return Err(ProviderError::BlockedByPrivacyPolicy {
                    provider: cfg.provider_id.clone(),
                    category: "conversations".to_string(),
                });
            }
            if req.has_file_attachments && !privacy.allow_cloud_files {
                return Err(ProviderError::BlockedByPrivacyPolicy {
                    provider: cfg.provider_id.clone(),
                    category: "file attachments".to_string(),
                });
            }
            if req.has_image_attachments && !privacy.allow_cloud_images {
                return Err(ProviderError::BlockedByPrivacyPolicy {
                    provider: cfg.provider_id.clone(),
                    category: "images".to_string(),
                });
            }
            if req.uses_profile_memory && !privacy.allow_cloud_memory {
                return Err(ProviderError::BlockedByPrivacyPolicy {
                    provider: cfg.provider_id.clone(),
                    category: "personal memory".to_string(),
                });
            }
            if preview.requires_confirmation {
                let preview_json = serde_json::to_value(&preview).unwrap_or_default();
                return Err(ProviderError::CloudConfirmationRequired {
                    provider: cfg.provider_id.clone(),
                    preview_json,
                });
            }
        }

        self.usage.check_request_budget(cfg, req)?;

        let breaker_key = format!("provider:{}", cfg.provider_id);
        if self.breakers.allow_request(&breaker_key).is_err() {
            return Err(ProviderError::CircuitOpen(cfg.provider_id.clone()));
        }

        let mut prepared = req.clone();
        prepared.model = target_model;
        if !is_local && privacy.redact_sensitive_context {
            for msg in &mut prepared.messages {
                if msg.role == "tool" {
                    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&msg.content) {
                        msg.content = serde_json::to_string(&scrub_json_value(&parsed))
                            .unwrap_or_else(|_| scrub_context_untruncated(&msg.content));
                    } else {
                        msg.content = scrub_context_untruncated(&msg.content);
                    }
                } else {
                    msg.content = scrub_context_untruncated(&msg.content);
                }
                for tc in &mut msg.tool_calls {
                    tc.arguments = scrub_json_value(&tc.arguments);
                }
            }
        }

        let adapter = build_adapter(cfg, Some(&self.vault))?;
        Ok((adapter, prepared, preview, breaker_key))
    }

    fn finalize_result(
        &self,
        cfg: &ProviderConfig,
        breaker_key: &str,
        fallback_used: bool,
        preview: CloudPrivacyPreview,
        res: Result<UnifiedChatResponse, ProviderError>,
    ) -> Result<UnifiedChatResponse, ProviderError> {
        match res {
            Ok(mut resp) => {
                let (cost, updated) = compute_verified_cost_usd(cfg.kind, &resp.model, &resp.usage);
                resp.estimated_cost_usd = cost;
                resp.pricing_updated_at = updated;
                resp.fallback_used = fallback_used;
                resp.privacy_preview = Some(preview);

                self.breakers.record_success(breaker_key);
                self.usage
                    .record_success(&cfg.provider_id, &resp.usage, cost, resp.duration_ms);
                Ok(resp)
            }
            Err(err) => {
                self.breakers
                    .record_failure(breaker_key, err.error_class(), err.to_string());
                self.usage.record_error(&cfg.provider_id, &err.to_string());
                Err(err)
            }
        }
    }

    async fn execute_single(
        &self,
        cfg: &ProviderConfig,
        req: &UnifiedChatRequest,
        op_mode: OperatingMode,
        privacy: &PrivacySettings,
        fallback_used: bool,
        cancel: &CancellationToken,
    ) -> Result<UnifiedChatResponse, ProviderError> {
        let (adapter, prepared, preview, breaker_key) =
            self.prepare_execution(cfg, req, op_mode, privacy)?;
        let res = if !prepared.tools.is_empty() {
            adapter.run_tool_exchange(&prepared, cancel).await
        } else {
            adapter.generate(&prepared, cancel).await
        };
        self.finalize_result(cfg, &breaker_key, fallback_used, preview, res)
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream_execute_single(
        &self,
        cfg: &ProviderConfig,
        req: &UnifiedChatRequest,
        op_mode: OperatingMode,
        privacy: &PrivacySettings,
        fallback_used: bool,
        tx: mpsc::Sender<StreamEvent>,
        emitted: Arc<AtomicBool>,
        cancel: &CancellationToken,
    ) -> Result<UnifiedChatResponse, ProviderError> {
        let (adapter, prepared, preview, breaker_key) =
            self.prepare_execution(cfg, req, op_mode, privacy)?;
        let (inner_tx, mut inner_rx) = mpsc::channel::<StreamEvent>(128);
        let fwd_emitted = Arc::clone(&emitted);
        let fwd_tx = tx.clone();
        let fwd = tokio::spawn(async move {
            while let Some(ev) = inner_rx.recv().await {
                if matches!(
                    ev,
                    StreamEvent::TextDelta { .. } | StreamEvent::ToolCallStart { .. }
                ) {
                    fwd_emitted.store(true, Ordering::Release);
                }
                let _ = fwd_tx.send(ev).await;
            }
        });
        let res = adapter.stream_events(&prepared, inner_tx, cancel).await;
        let _ = fwd.await;
        self.finalize_result(cfg, &breaker_key, fallback_used, preview, res)
    }

    /// Synchronizes local Ollama defaults (`SonConfig.models`) into `ollama_local` when it still
    /// points at baseline or legacy defaults, preserving explicit custom user model overrides.
    pub fn sync_ollama_defaults(
        &self,
        ollama_host: &str,
        main_model: &str,
        coding_model: &str,
        planner_model: &str,
        vision_model: &str,
        embed_model: &str,
    ) {
        let mut guard = self.catalog.lock();
        let mut changed = false;
        for p in &mut guard.providers {
            if p.provider_id != "ollama_local" || p.kind != ProviderKind::Ollama {
                continue;
            }
            if !ollama_host.trim().is_empty()
                && p.base_url.as_deref() == Some("http://localhost:11434")
                && p.base_url.as_deref() != Some(ollama_host)
            {
                p.base_url = Some(ollama_host.to_string());
                changed = true;
            }
            let migrated_def = crate::types::migrate_legacy_ollama_model_name(&p.default_model);
            let desired_def = if migrated_def.is_empty()
                || migrated_def.eq_ignore_ascii_case("qwen3.5:4b")
            {
                main_model.to_string()
            } else {
                migrated_def
            };
            if desired_def != p.default_model {
                p.default_model = desired_def;
                changed = true;
            }

            let desired_roles = [
                (TaskRole::DefaultChat, main_model, p.default_model.eq_ignore_ascii_case(main_model)),
                (TaskRole::FastResponse, main_model, p.default_model.eq_ignore_ascii_case(main_model)),
                (TaskRole::Summarization, main_model, p.default_model.eq_ignore_ascii_case(main_model)),
                (TaskRole::Coding, coding_model, true),
                (TaskRole::Planning, planner_model, true),
                (TaskRole::Vision, vision_model, true),
                (TaskRole::Embedding, embed_model, true),
            ];
            for (role, target, allow_seed) in desired_roles {
                match p.task_models.get_mut(&role) {
                    Some(existing) => {
                        let migrated = crate::types::migrate_legacy_ollama_model_name(existing);
                        if migrated != *existing && !migrated.is_empty() {
                            *existing = migrated;
                            changed = true;
                        }
                    }
                    None if allow_seed && !target.trim().is_empty() => {
                        p.task_models.insert(role, target.to_string());
                        changed = true;
                    }
                    None => {}
                }
            }
        }
        if changed {
            persist_catalog(&self.catalog_path, &guard);
        }
    }
}

fn migrate_legacy_ollama_providers(catalog: &mut ProvidersCatalog) -> bool {
    let mut changed = false;
    let defaults = crate::types::default_ollama_task_models();
    for p in &mut catalog.providers {
        if p.kind != ProviderKind::Ollama {
            continue;
        }
        let migrated_def = crate::types::migrate_legacy_ollama_model_name(&p.default_model);
        if migrated_def != p.default_model && !migrated_def.is_empty() {
            p.default_model = migrated_def;
            changed = true;
        }
        for model in p.task_models.values_mut() {
            let migrated = crate::types::migrate_legacy_ollama_model_name(model);
            if migrated != *model && !migrated.is_empty() {
                *model = migrated;
                changed = true;
            }
        }
        let using_default_main = p.default_model.eq_ignore_ascii_case("qwen3.5:4b");
        for (role, def_model) in &defaults {
            if p.task_models.contains_key(role) {
                continue;
            }
            let should_seed = match role {
                TaskRole::Coding | TaskRole::Planning | TaskRole::Vision | TaskRole::Embedding => {
                    true
                }
                TaskRole::DefaultChat | TaskRole::Summarization | TaskRole::FastResponse => {
                    using_default_main
                }
            };
            if should_seed {
                p.task_models.insert(*role, def_model.clone());
                changed = true;
            }
        }
    }
    changed
}

fn is_config_local(cfg: &ProviderConfig) -> bool {
    if cfg.kind.is_inherently_local() {
        return true;
    }
    if cfg.kind == ProviderKind::GenericOpenAiCompatible {
        if let Some(url) = &cfg.base_url {
            if let Ok(parsed) = url::Url::parse(url) {
                return matches!(
                    parsed.host_str().map(|s| s.to_ascii_lowercase()).as_deref(),
                    Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
                );
            }
        }
    }
    false
}

fn persist_catalog(path: &Path, cat: &ProvidersCatalog) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cat) {
        let _ = fs::write(path, json);
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn migrates_legacy_ollama_catalog_and_preserves_custom_models() {
        let dir = TempDir::new().unwrap();
        let pdir = dir.path().join("providers");
        fs::create_dir_all(&pdir).unwrap();
        fs::write(
            pdir.join("providers.json"),
            r#"{
  "active_provider_id": "ollama_local",
  "task_routing": {},
  "providers": [
    {
      "provider_id": "ollama_local",
      "kind": "ollama",
      "display_name": "Ollama (Local)",
      "base_url": "http://localhost:11434",
      "enabled": true,
      "is_primary": true,
      "priority": 1,
      "default_model": "llama3.2:latest",
      "task_models": {
        "coding": "qwen2.5-coder:7b",
        "planning": "custom-planner:14b"
      }
    }
  ]
}"#,
        )
        .unwrap();

        let vault = Arc::new(DpapiSecretVault::open(
            dir.path().join("vault.json"),
            "prof_mig",
        ));
        let router = ProviderRouter::open(dir.path(), vault);
        let cfg = router.get_provider_config("ollama_local").unwrap();
        assert_eq!(cfg.default_model, "qwen3.5:4b");
        assert_eq!(
            cfg.task_models.get(&TaskRole::Coding).map(String::as_str),
            Some("mimo-v2.6")
        );
        assert_eq!(
            cfg.task_models.get(&TaskRole::Planning).map(String::as_str),
            Some("custom-planner:14b")
        );
        assert_eq!(
            cfg.task_models.get(&TaskRole::Vision).map(String::as_str),
            Some("qwen3-vl:8b")
        );
        assert_eq!(
            cfg.task_models.get(&TaskRole::Embedding).map(String::as_str),
            Some("nomic-embed-text:latest")
        );
    }
}
