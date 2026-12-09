//! Profile-scoped external service connector manager, DPAPI OAuth governance,
//! and `DefensiveToolRegistry` registration (`Phase 4` & `Phase 5`).

use crate::github::GitHubClient;
use crate::gmail::GmailClient;
use crate::google_calendar::GoogleCalendarClient;
use crate::google_drive::GoogleDriveClient;
use crate::ledger::{
    ConnectorExecutionLedger, ExecutionLedgerEntry, LedgerPreflight, LedgerStatus,
};
use crate::microsoft_graph::MicrosoftGraphClient;
use crate::notion::NotionClient;
use crate::oauth::{
    is_token_expired, ConnectorError, LoopbackOAuthStatus, OAuthFlowManager, OAuthPkceRequest,
};
use crate::provider::{builtin_manifests, ConnectorPermissionTier};
use crate::slack::SlackClient;
use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_security::wrap_untrusted_content;
use son_tools::{
    DefensiveToolRegistry, ToolCategory, ToolDefinition, ToolHandler, ToolRegistryError,
};
use son_windows::DpapiSecretVault;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Supported external service integration families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorKind {
    #[serde(rename = "github", alias = "git_hub")]
    GitHub,
    GoogleCalendar,
    Gmail,
    GoogleDrive,
    MicrosoftGraph,
    Slack,
    Notion,
}

impl ConnectorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GoogleCalendar => "google_calendar",
            Self::Gmail => "gmail",
            Self::GoogleDrive => "google_drive",
            Self::MicrosoftGraph => "microsoft_graph",
            Self::Slack => "slack",
            Self::Notion => "notion",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::GitHub => "https://api.github.com",
            Self::GoogleCalendar => "https://www.googleapis.com/calendar/v3",
            Self::Gmail => "https://gmail.googleapis.com/gmail/v1",
            Self::GoogleDrive => "https://www.googleapis.com/drive/v3",
            Self::MicrosoftGraph => "https://graph.microsoft.com/v1.0",
            Self::Slack => "https://slack.com/api",
            Self::Notion => "https://api.notion.com/v1",
        }
    }

    pub fn default_auth_endpoint(self) -> &'static str {
        match self {
            Self::GitHub => "https://github.com/login/oauth/authorize",
            Self::GoogleCalendar | Self::Gmail | Self::GoogleDrive => {
                "https://accounts.google.com/o/oauth2/v2/auth"
            }
            Self::MicrosoftGraph => {
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize"
            }
            Self::Slack => "https://slack.com/oauth/v2/authorize",
            Self::Notion => "https://api.notion.com/v1/oauth/authorize",
        }
    }

    pub fn default_token_endpoint(self) -> &'static str {
        match self {
            Self::GitHub => "https://github.com/login/oauth/access_token",
            Self::GoogleCalendar | Self::Gmail | Self::GoogleDrive => {
                "https://oauth2.googleapis.com/token"
            }
            Self::MicrosoftGraph => {
                "https://login.microsoftonline.com/common/oauth2/v2.0/token"
            }
            Self::Slack => "https://slack.com/api/oauth.v2.access",
            Self::Notion => "https://api.notion.com/v1/oauth/token",
        }
    }

    pub fn default_scopes(self) -> Vec<String> {
        builtin_manifests()
            .into_iter()
            .find(|m| m.id == self.as_str())
            .map(|m| m.default_scopes)
            .unwrap_or_default()
    }

    pub fn default_revocation_endpoint(self) -> Option<&'static str> {
        match self {
            Self::GoogleCalendar | Self::Gmail | Self::GoogleDrive => {
                Some("https://oauth2.googleapis.com/revoke")
            }
            Self::Slack => Some("https://slack.com/api/auth.revoke"),
            Self::GitHub | Self::MicrosoftGraph | Self::Notion => None,
        }
    }
}

/// Non-secret persisted connector settings belonging strictly to one user profile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ConnectorConfig {
    pub connector_id: String,
    pub kind: ConnectorKind,
    pub display_name: String,
    pub base_url: String,
    pub auth_endpoint: String,
    pub token_endpoint: String,
    pub revocation_endpoint: Option<String>,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub enabled: bool,
    pub read_only: bool,
    #[serde(default)]
    pub permission_tier: ConnectorPermissionTier,
    #[serde(default)]
    pub allowed_operations: Vec<String>,
    pub account_label: Option<String>,
    pub last_status: String,
    pub last_checked_utc: Option<String>,
}

impl ConnectorConfig {
    /// Resolve effective 3-tier trust posture honoring legacy `read_only` booleans cleanly.
    pub fn effective_permission_tier(&self) -> ConnectorPermissionTier {
        if self.read_only {
            ConnectorPermissionTier::ReadOnly
        } else {
            self.permission_tier
        }
    }
}

impl Default for ConnectorConfig {
    fn default() -> Self {
        Self {
            connector_id: "github".to_string(),
            kind: ConnectorKind::GitHub,
            display_name: "GitHub".to_string(),
            base_url: ConnectorKind::GitHub.default_base_url().to_string(),
            auth_endpoint: ConnectorKind::GitHub.default_auth_endpoint().to_string(),
            token_endpoint: ConnectorKind::GitHub.default_token_endpoint().to_string(),
            revocation_endpoint: ConnectorKind::GitHub
                .default_revocation_endpoint()
                .map(str::to_string),
            client_id: String::new(),
            scopes: ConnectorKind::GitHub.default_scopes(),
            enabled: false,
            read_only: true,
            permission_tier: ConnectorPermissionTier::ReadOnly,
            allowed_operations: Vec::new(),
            account_label: None,
            last_status: "disconnected".to_string(),
            last_checked_utc: None,
        }
    }
}

/// Non-secret IPC/UI summary for a connector (never reveals tokens).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectorSummary {
    #[serde(flatten)]
    pub config: ConnectorConfig,
    pub connected: bool,
    pub granted_scopes: Vec<String>,
    pub expires_at_utc: Option<String>,
    #[serde(default)]
    pub has_refresh_token: bool,
    #[serde(default)]
    pub reauth_required: bool,
}

/// Profile-scoped external service connector manager.
#[derive(Debug)]
pub struct ConnectorManager {
    profile_id: String,
    config_path: PathBuf,
    vault: Arc<DpapiSecretVault>,
    oauth: OAuthFlowManager,
    ledger: Arc<ConnectorExecutionLedger>,
    connectors: Mutex<Vec<ConnectorConfig>>,
}

impl ConnectorManager {
    pub fn open(profile_root: &Path, vault: Arc<DpapiSecretVault>) -> Self {
        let profile_id = profile_root
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("prof_default")
            .to_string();
        Self::open_for_profile(profile_id, profile_root, vault)
    }

    pub fn open_for_profile(
        profile_id: impl Into<String>,
        profile_root: &Path,
        vault: Arc<DpapiSecretVault>,
    ) -> Self {
        let dir = profile_root.join("connectors");
        let _ = fs::create_dir_all(&dir);
        let config_path = dir.join("connectors.json");
        let ledger = Arc::new(ConnectorExecutionLedger::open(
            dir.join("execution_ledger.json"),
        ));

        let mut list = if config_path.is_file() {
            fs::read_to_string(&config_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Vec<ConnectorConfig>>(&raw).ok())
                .unwrap_or_default()
        } else {
            default_connectors()
        };
        if list.is_empty() {
            list = default_connectors();
        } else {
            for def in default_connectors() {
                if !list.iter().any(|c| c.connector_id == def.connector_id) {
                    list.push(def);
                }
            }
        }
        for c in &mut list {
            if c.revocation_endpoint.is_none() {
                c.revocation_endpoint = c.kind.default_revocation_endpoint().map(str::to_string);
            }
        }
        persist_connectors(&config_path, &list);

        Self {
            profile_id: profile_id.into(),
            config_path,
            vault,
            oauth: OAuthFlowManager::new(),
            ledger,
            connectors: Mutex::new(list),
        }
    }

    pub fn profile_id(&self) -> &str {
        &self.profile_id
    }

    pub fn execution_ledger(&self, limit: usize) -> Vec<ExecutionLedgerEntry> {
        self.ledger.list_recent(limit)
    }

    pub fn list_connectors(&self) -> Vec<ConnectorSummary> {
        let guard = self.connectors.lock();
        guard
            .iter()
            .map(|cfg| self.to_summary(cfg.clone()))
            .collect()
    }

    pub fn get_connector(&self, connector_id: &str) -> Option<ConnectorConfig> {
        self.connectors
            .lock()
            .iter()
            .find(|c| c.connector_id == connector_id)
            .cloned()
    }

    pub fn configure_connector(
        &self,
        mut cfg: ConnectorConfig,
    ) -> Result<ConnectorSummary, ConnectorError> {
        if cfg.connector_id.trim().is_empty() {
            return Err(ConnectorError::Unavailable(
                "connector_id cannot be empty".to_string(),
            ));
        }
        for (field_name, raw_url) in [
            ("base_url", cfg.base_url.as_str()),
            ("auth_endpoint", cfg.auth_endpoint.as_str()),
            ("token_endpoint", cfg.token_endpoint.as_str()),
        ] {
            if let Err(reason) = validate_connector_url(raw_url) {
                return Err(ConnectorError::OAuthError(
                    cfg.connector_id.clone(),
                    format!("Invalid {field_name}: {reason}"),
                ));
            }
        }
        if let Some(ref rev) = cfg.revocation_endpoint {
            if let Err(reason) = validate_connector_url(rev) {
                return Err(ConnectorError::OAuthError(
                    cfg.connector_id.clone(),
                    format!("Invalid revocation_endpoint: {reason}"),
                ));
            }
        }
        // Keep boolean read_only synchronized with 3-tier permission_tier unless caller cleared both.
        if cfg.permission_tier == ConnectorPermissionTier::ReadOnly && !cfg.read_only {
            cfg.permission_tier = ConnectorPermissionTier::AskEveryTime;
        } else if cfg.read_only {
            cfg.permission_tier = ConnectorPermissionTier::ReadOnly;
        }
        let mut guard = self.connectors.lock();
        if let Some(slot) = guard
            .iter_mut()
            .find(|c| c.connector_id == cfg.connector_id)
        {
            *slot = cfg.clone();
        } else {
            guard.push(cfg.clone());
        }
        persist_connectors(&self.config_path, &guard);
        Ok(self.to_summary(cfg))
    }

    /// Update a connector's 3-tier scoped trust policy (`ReadOnly`, `AskEveryTime`, `AllowSpecificActions`).
    pub fn set_permission_policy(
        &self,
        connector_id: &str,
        tier: ConnectorPermissionTier,
        allowed_operations: Vec<String>,
    ) -> Result<ConnectorSummary, ConnectorError> {
        let mut guard = self.connectors.lock();
        let entry = guard
            .iter_mut()
            .find(|c| c.connector_id == connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        entry.permission_tier = tier;
        entry.read_only = tier == ConnectorPermissionTier::ReadOnly;
        entry.allowed_operations = allowed_operations;
        let cloned = entry.clone();
        persist_connectors(&self.config_path, &guard);
        Ok(self.to_summary(cloned))
    }

    pub fn begin_oauth_pkce(
        &self,
        connector_id: &str,
        client_id_override: Option<&str>,
        redirect_uri: &str,
        scopes_override: Option<Vec<String>>,
    ) -> Result<OAuthPkceRequest, ConnectorError> {
        let cfg = self
            .get_connector(connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        let cid = client_id_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&cfg.client_id);
        let scopes = scopes_override.unwrap_or_else(|| cfg.scopes.clone());
        self.oauth
            .begin_pkce(connector_id, &cfg.auth_endpoint, cid, redirect_uri, &scopes)
    }

    pub async fn begin_loopback_oauth(
        self: &Arc<Self>,
        connector_id: &str,
        client_id_override: Option<&str>,
        scopes_override: Option<Vec<String>>,
        timeout_secs: u64,
    ) -> Result<OAuthPkceRequest, ConnectorError> {
        let cfg = self
            .get_connector(connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        let cid = client_id_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&cfg.client_id)
            .to_string();
        if cid.trim().is_empty() {
            return Err(ConnectorError::OAuthError(
                connector_id.to_string(),
                "OAuth Client ID is required before initiating PKCE flow.".to_string(),
            ));
        }
        let scopes = scopes_override.unwrap_or_else(|| cfg.scopes.clone());
        let mgr = Arc::clone(self);
        let conn_key = connector_id.to_string();
        self.oauth
            .begin_loopback_pkce(
                connector_id,
                &cfg.auth_endpoint,
                &cfg.token_endpoint,
                &cid,
                &scopes,
                timeout_secs,
                Arc::clone(&self.vault),
                move |res| match res {
                    Ok(ts) => {
                        let _ = mgr.mark_connected_state(
                            &conn_key,
                            "oauth_connected",
                            ts.account_label,
                        );
                    }
                    Err(err) => {
                        let mut g = mgr.connectors.lock();
                        if let Some(entry) = g.iter_mut().find(|c| c.connector_id == conn_key) {
                            entry.last_status = format!("oauth_error: {err}");
                            entry.last_checked_utc = Some(Utc::now().to_rfc3339());
                            persist_connectors(&mgr.config_path, &g);
                        }
                    }
                },
            )
            .await
    }

    pub fn loopback_oauth_status(&self, session_id: &str) -> LoopbackOAuthStatus {
        self.oauth.loopback_status(session_id)
    }

    /// Directly invokes OAuth token refresh for testing or explicit user refresh.
    pub async fn refresh_connector_token(
        &self,
        connector_id: &str,
    ) -> Result<ConnectorSummary, ConnectorError> {
        let cfg = self
            .get_connector(connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        let _ = self
            .oauth
            .refresh_access_token(
                connector_id,
                &cfg.token_endpoint,
                &cfg.client_id,
                &self.vault,
            )
            .await?;
        self.mark_connected_state(connector_id, "token_refreshed", None)
    }

    pub async fn complete_oauth_exchange(
        &self,
        connector_id: &str,
        client_id_override: Option<&str>,
        code: &str,
        state: &str,
    ) -> Result<ConnectorSummary, ConnectorError> {
        let cfg = self
            .get_connector(connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        let cid = client_id_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&cfg.client_id);
        let _token_set = self
            .oauth
            .exchange_code(
                connector_id,
                &cfg.token_endpoint,
                cid,
                code,
                state,
                &self.vault,
            )
            .await?;

        self.mark_connected_state(connector_id, "oauth_connected", None)
    }

    pub fn set_personal_token(
        &self,
        connector_id: &str,
        token: &str,
        scopes: Option<Vec<String>>,
        account_label: Option<String>,
    ) -> Result<ConnectorSummary, ConnectorError> {
        let cfg = self
            .get_connector(connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        let eff_scopes = scopes.unwrap_or_else(|| cfg.scopes.clone());
        self.oauth.store_personal_token(
            connector_id,
            token,
            eff_scopes,
            account_label.clone(),
            &self.vault,
        )?;
        self.mark_connected_state(connector_id, "token_connected", account_label)
    }

    pub fn disconnect_connector(
        &self,
        connector_id: &str,
    ) -> Result<ConnectorSummary, ConnectorError> {
        let _ = self.oauth.revoke_local_token(connector_id, &self.vault)?;
        self.clear_connector_state(connector_id)
    }

    pub async fn disconnect_connector_async(
        &self,
        connector_id: &str,
    ) -> Result<ConnectorSummary, ConnectorError> {
        let rev_ep = self
            .get_connector(connector_id)
            .and_then(|c| c.revocation_endpoint);
        let _ = self
            .oauth
            .revoke_remote_and_local(connector_id, rev_ep.as_deref(), &self.vault)
            .await?;
        self.clear_connector_state(connector_id)
    }

    pub fn allow_tools_in_policy(&self, policy: &son_security::SecurityPolicyEngine) {
        for manifest in builtin_manifests() {
            for op in manifest.operations {
                policy.allow_tool(op.tool_name);
            }
        }
    }

    fn clear_connector_state(
        &self,
        connector_id: &str,
    ) -> Result<ConnectorSummary, ConnectorError> {
        let mut guard = self.connectors.lock();
        let entry = guard
            .iter_mut()
            .find(|c| c.connector_id == connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        entry.enabled = false;
        entry.account_label = None;
        entry.last_status = "disconnected".to_string();
        entry.last_checked_utc = Some(Utc::now().to_rfc3339());
        let cloned = entry.clone();
        persist_connectors(&self.config_path, &guard);
        Ok(self.to_summary(cloned))
    }

    pub async fn test_connector(&self, connector_id: &str) -> Result<Value, ConnectorError> {
        let cfg = self
            .get_connector(connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        let token = self
            .oauth
            .load_valid_token(
                connector_id,
                &cfg.token_endpoint,
                &cfg.client_id,
                &self.vault,
            )
            .await?;
        let res = match cfg.kind {
            ConnectorKind::GitHub => {
                GitHubClient::new(connector_id, &cfg.base_url)
                    .test_connection(&token.access_token)
                    .await?
            }
            ConnectorKind::GoogleCalendar => {
                GoogleCalendarClient::new(connector_id, &cfg.base_url)
                    .test_connection(&token.access_token)
                    .await?
            }
            ConnectorKind::Gmail => {
                GmailClient::new(connector_id, &cfg.base_url)
                    .test_connection(&token.access_token)
                    .await?
            }
            ConnectorKind::GoogleDrive => {
                GoogleDriveClient::new(connector_id, &cfg.base_url)
                    .test_connection(&token.access_token)
                    .await?
            }
            ConnectorKind::MicrosoftGraph => {
                MicrosoftGraphClient::new(connector_id, &cfg.base_url)
                    .test_connection(&token.access_token)
                    .await?
            }
            ConnectorKind::Slack => {
                SlackClient::new(connector_id, &cfg.base_url)
                    .test_connection(&token.access_token)
                    .await?
            }
            ConnectorKind::Notion => {
                NotionClient::new(connector_id, &cfg.base_url)
                    .test_connection(&token.access_token)
                    .await?
            }
        };
        let label = res
            .get("account_label")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let _ = self.mark_connected_state(connector_id, "healthy", label);
        Ok(res)
    }

    pub async fn invoke_operation(
        &self,
        connector_id: &str,
        operation: &str,
        args: &Value,
    ) -> Result<Value, ConnectorError> {
        self.invoke_operation_with_approval(connector_id, operation, args, None)
            .await
    }

    pub async fn invoke_operation_with_approval(
        &self,
        connector_id: &str,
        operation: &str,
        args: &Value,
        approval_id: Option<&str>,
    ) -> Result<Value, ConnectorError> {
        let cfg = self
            .get_connector(connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        if !cfg.enabled {
            return Err(ConnectorError::Unavailable(connector_id.to_string()));
        }
        let is_write = builtin_manifests()
            .into_iter()
            .find(|m| m.id == cfg.kind.as_str())
            .and_then(|m| m.operations.into_iter().find(|o| o.operation == operation))
            .map(|o| o.is_write)
            .unwrap_or_else(|| {
                matches!(
                    operation,
                    "create_issue"
                        | "create_event"
                        | "send_message"
                        | "upload_text_file"
                        | "send_mail"
                        | "post_message"
                        | "create_page"
                )
            });
        let tier = cfg.effective_permission_tier();
        if is_write && tier == ConnectorPermissionTier::ReadOnly {
            return Err(ConnectorError::ReadOnlyViolation(connector_id.to_string()));
        }
        if is_write
            && tier == ConnectorPermissionTier::AllowSpecificActions
            && !cfg.allowed_operations.iter().any(|op| op == operation)
        {
            return Err(ConnectorError::ReadOnlyViolation(format!(
                "{connector_id}.{operation} (not in allowed_operations scope)"
            )));
        }
        let effective_aid =
            approval_id.or_else(|| args.get("_approval_id").and_then(|v| v.as_str()));
        if is_write
            && tier == ConnectorPermissionTier::AskEveryTime
            && effective_aid.map(str::trim).filter(|s| !s.is_empty()).is_none()
        {
            return Err(ConnectorError::ReadOnlyViolation(format!(
                "{connector_id}.{operation} requires explicit operator approval_id in ask_every_time mode"
            )));
        }
        let token = self
            .oauth
            .load_valid_token(
                connector_id,
                &cfg.token_endpoint,
                &cfg.client_id,
                &self.vault,
            )
            .await?;

        let account_lbl = cfg
            .account_label
            .clone()
            .or_else(|| token.account_label.clone())
            .unwrap_or_else(|| "default_account".to_string());

        let mut ledger_key: Option<String> = None;
        if is_write {
            let target = match operation {
                "create_issue" => {
                    let owner = args
                        .get("owner")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let repo = args
                        .get("repo")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let title = args
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    if owner.is_empty() || repo.is_empty() || title.is_empty() {
                        return Err(ConnectorError::OAuthError(
                            connector_id.to_string(),
                            "GitHub create_issue requires non-empty owner, repo, and title."
                                .to_string(),
                        ));
                    }
                    format!("{owner}/{repo}")
                }
                "create_event" => {
                    let start = args
                        .get("start")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let end = args
                        .get("end")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    if cfg.kind == ConnectorKind::MicrosoftGraph {
                        let subject = args
                            .get("subject")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        if subject.is_empty() || start.is_empty() || end.is_empty() {
                            return Err(ConnectorError::OAuthError(
                                connector_id.to_string(),
                                "Microsoft Graph create_event requires non-empty subject, start, and end."
                                    .to_string(),
                            ));
                        }
                        subject.to_string()
                    } else {
                        let cal = args
                            .get("calendar_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("primary")
                            .trim();
                        let summary = args
                            .get("summary")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        if summary.is_empty() || start.is_empty() || end.is_empty() {
                            return Err(ConnectorError::OAuthError(
                                connector_id.to_string(),
                                "Google Calendar create_event requires non-empty summary, start, and end."
                                    .to_string(),
                            ));
                        }
                        cal.to_string()
                    }
                }
                "send_message" | "send_mail" => {
                    let to = args.get("to").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let sub = args.get("subject").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if to.is_empty() || sub.is_empty() {
                        return Err(ConnectorError::OAuthError(
                            connector_id.to_string(),
                            format!("{operation} requires non-empty recipient 'to' and 'subject'."),
                        ));
                    }
                    to.to_string()
                }
                "upload_text_file" => args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("untitled.txt")
                    .trim()
                    .to_string(),
                "post_message" => {
                    let ch = args.get("channel").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let txt = args.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if ch.is_empty() || txt.is_empty() {
                        return Err(ConnectorError::OAuthError(
                            connector_id.to_string(),
                            "Slack post_message requires non-empty channel and text.".to_string(),
                        ));
                    }
                    ch.to_string()
                }
                "create_page" => {
                    let pid = args
                        .get("parent_page_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let title = args.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if pid.is_empty() || title.is_empty() {
                        return Err(ConnectorError::OAuthError(
                            connector_id.to_string(),
                            "Notion create_page requires non-empty parent_page_id and title."
                                .to_string(),
                        ));
                    }
                    pid.to_string()
                }
                _ => String::new(),
            };

            match self.ledger.preflight_mutation(
                &self.profile_id,
                connector_id,
                &account_lbl,
                operation,
                &target,
                args,
                effective_aid,
            )? {
                LedgerPreflight::DuplicateSucceeded { entry } => {
                    let cached = entry.result_data.unwrap_or_else(|| json!({}));
                    return Ok(json!({
                        "connector_id": connector_id,
                        "operation": operation,
                        "deduplicated": true,
                        "idempotency_key": entry.idempotency_key,
                        "data": cached,
                    }));
                }
                LedgerPreflight::Proceed { idempotency_key } => {
                    ledger_key = Some(idempotency_key);
                }
            }
        }

        let exec_res = match (cfg.kind, operation) {
            (ConnectorKind::GitHub, "list_repos") => {
                let per_page = args.get("per_page").and_then(|v| v.as_u64()).unwrap_or(15) as u32;
                let page = args.get("page").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                GitHubClient::new(connector_id, &cfg.base_url)
                    .list_repos_paged(&token.access_token, per_page, page)
                    .await
            }
            (ConnectorKind::GitHub, "list_issues") => {
                let owner = args
                    .get("owner")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let repo = args
                    .get("repo")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let state = args.get("state").and_then(|v| v.as_str()).unwrap_or("open");
                let page = args.get("page").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                let per_page = args.get("per_page").and_then(|v| v.as_u64()).unwrap_or(20) as u32;
                GitHubClient::new(connector_id, &cfg.base_url)
                    .list_issues_paged(&token.access_token, owner, repo, state, page, per_page)
                    .await
            }
            (ConnectorKind::GitHub, "create_issue") => {
                let owner = args
                    .get("owner")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let repo = args
                    .get("repo")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let title = args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let body = args.get("body").and_then(|v| v.as_str());
                GitHubClient::new(connector_id, &cfg.base_url)
                    .create_issue(&token.access_token, owner, repo, title, body)
                    .await
            }
            (ConnectorKind::GoogleCalendar, "list_calendars") => {
                GoogleCalendarClient::new(connector_id, &cfg.base_url)
                    .list_calendars(&token.access_token)
                    .await
            }
            (ConnectorKind::GoogleCalendar, "list_events") => {
                let cal_id = args
                    .get("calendar_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("primary");
                let max_res = args
                    .get("max_results")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(15) as u32;
                let page_tok = args.get("page_token").and_then(|v| v.as_str());
                GoogleCalendarClient::new(connector_id, &cfg.base_url)
                    .list_events_paged(&token.access_token, cal_id, max_res, page_tok)
                    .await
            }
            (ConnectorKind::GoogleCalendar, "create_event") => {
                let cal_id = args
                    .get("calendar_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("primary");
                let summary = args
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let start = args
                    .get("start")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let end = args.get("end").and_then(|v| v.as_str()).unwrap_or_default();
                let desc = args.get("description").and_then(|v| v.as_str());
                GoogleCalendarClient::new(connector_id, &cfg.base_url)
                    .create_event(&token.access_token, cal_id, summary, start, end, desc)
                    .await
            }
            (ConnectorKind::Gmail, "list_messages") => {
                let query = args.get("query").and_then(|v| v.as_str());
                let max_res = args.get("max_results").and_then(|v| v.as_u64()).unwrap_or(15) as u32;
                GmailClient::new(connector_id, &cfg.base_url)
                    .list_messages(&token.access_token, query, max_res)
                    .await
            }
            (ConnectorKind::Gmail, "read_message") => {
                let msg_id = args.get("message_id").and_then(|v| v.as_str()).unwrap_or_default();
                GmailClient::new(connector_id, &cfg.base_url)
                    .read_message(&token.access_token, msg_id)
                    .await
            }
            (ConnectorKind::Gmail, "send_message") => {
                let to = args.get("to").and_then(|v| v.as_str()).unwrap_or_default();
                let subject = args.get("subject").and_then(|v| v.as_str()).unwrap_or_default();
                let body = args.get("body").and_then(|v| v.as_str()).unwrap_or_default();
                GmailClient::new(connector_id, &cfg.base_url)
                    .send_message(&token.access_token, to, subject, body)
                    .await
            }
            (ConnectorKind::GoogleDrive, "list_files") => {
                let query = args.get("query").and_then(|v| v.as_str());
                let size = args.get("page_size").and_then(|v| v.as_u64()).unwrap_or(20) as u32;
                GoogleDriveClient::new(connector_id, &cfg.base_url)
                    .list_files(&token.access_token, query, size)
                    .await
            }
            (ConnectorKind::GoogleDrive, "read_metadata") => {
                let fid = args.get("file_id").and_then(|v| v.as_str()).unwrap_or_default();
                GoogleDriveClient::new(connector_id, &cfg.base_url)
                    .read_metadata(&token.access_token, fid)
                    .await
            }
            (ConnectorKind::GoogleDrive, "upload_text_file") => {
                let name = args.get("name").and_then(|v| v.as_str()).unwrap_or_default();
                let content = args.get("content").and_then(|v| v.as_str()).unwrap_or_default();
                let mime = args.get("mime_type").and_then(|v| v.as_str());
                GoogleDriveClient::new(connector_id, &cfg.base_url)
                    .upload_text_file(&token.access_token, name, content, mime)
                    .await
            }
            (ConnectorKind::MicrosoftGraph, "list_messages") => {
                let top = args.get("top").and_then(|v| v.as_u64()).unwrap_or(15) as u32;
                MicrosoftGraphClient::new(connector_id, &cfg.base_url)
                    .list_messages(&token.access_token, top)
                    .await
            }
            (ConnectorKind::MicrosoftGraph, "list_events") => {
                let top = args.get("top").and_then(|v| v.as_u64()).unwrap_or(15) as u32;
                MicrosoftGraphClient::new(connector_id, &cfg.base_url)
                    .list_events(&token.access_token, top)
                    .await
            }
            (ConnectorKind::MicrosoftGraph, "list_drive_items") => {
                MicrosoftGraphClient::new(connector_id, &cfg.base_url)
                    .list_drive_items(&token.access_token)
                    .await
            }
            (ConnectorKind::MicrosoftGraph, "send_mail") => {
                let to = args.get("to").and_then(|v| v.as_str()).unwrap_or_default();
                let subject = args.get("subject").and_then(|v| v.as_str()).unwrap_or_default();
                let body = args.get("body").and_then(|v| v.as_str()).unwrap_or_default();
                MicrosoftGraphClient::new(connector_id, &cfg.base_url)
                    .send_mail(&token.access_token, to, subject, body)
                    .await
            }
            (ConnectorKind::MicrosoftGraph, "create_event") => {
                let subject = args.get("subject").and_then(|v| v.as_str()).unwrap_or_default();
                let start = args.get("start").and_then(|v| v.as_str()).unwrap_or_default();
                let end = args.get("end").and_then(|v| v.as_str()).unwrap_or_default();
                MicrosoftGraphClient::new(connector_id, &cfg.base_url)
                    .create_event(&token.access_token, subject, start, end)
                    .await
            }
            (ConnectorKind::Slack, "list_channels") => {
                SlackClient::new(connector_id, &cfg.base_url)
                    .list_channels(&token.access_token)
                    .await
            }
            (ConnectorKind::Slack, "list_messages") => {
                let ch = args.get("channel").and_then(|v| v.as_str()).unwrap_or_default();
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as u32;
                SlackClient::new(connector_id, &cfg.base_url)
                    .list_messages(&token.access_token, ch, limit)
                    .await
            }
            (ConnectorKind::Slack, "post_message") => {
                let ch = args.get("channel").and_then(|v| v.as_str()).unwrap_or_default();
                let txt = args.get("text").and_then(|v| v.as_str()).unwrap_or_default();
                SlackClient::new(connector_id, &cfg.base_url)
                    .post_message(&token.access_token, ch, txt)
                    .await
            }
            (ConnectorKind::Notion, "search") => {
                let q = args.get("query").and_then(|v| v.as_str());
                NotionClient::new(connector_id, &cfg.base_url)
                    .search(&token.access_token, q)
                    .await
            }
            (ConnectorKind::Notion, "get_page") => {
                let pid = args.get("page_id").and_then(|v| v.as_str()).unwrap_or_default();
                NotionClient::new(connector_id, &cfg.base_url)
                    .get_page(&token.access_token, pid)
                    .await
            }
            (ConnectorKind::Notion, "create_page") => {
                let parent = args.get("parent_page_id").and_then(|v| v.as_str()).unwrap_or_default();
                let title = args.get("title").and_then(|v| v.as_str()).unwrap_or_default();
                let content = args.get("content").and_then(|v| v.as_str());
                NotionClient::new(connector_id, &cfg.base_url)
                    .create_page(&token.access_token, parent, title, content)
                    .await
            }
            _ => Err(ConnectorError::Unavailable(format!(
                "{connector_id}.{operation}"
            ))),
        };

        let raw = match exec_res {
            Ok(v) => {
                if let Some(lk) = &ledger_key {
                    self.ledger
                        .mark_outcome(lk, LedgerStatus::Succeeded, Some(v.clone()), None);
                }
                v
            }
            Err(err) => {
                if let Some(lk) = &ledger_key {
                    let st = match &err {
                        ConnectorError::Network { .. } => LedgerStatus::Uncertain,
                        ConnectorError::ApiError { status, .. } if *status >= 500 => {
                            LedgerStatus::Uncertain
                        }
                        _ => LedgerStatus::Failed,
                    };
                    self.ledger
                        .mark_outcome(lk, st, None, Some(err.to_string()));
                }
                return Err(err);
            }
        };

        let pretty = serde_json::to_string_pretty(&raw).unwrap_or_else(|_| raw.to_string());
        let wrapped = wrap_untrusted_content(
            &pretty,
            &format!("connector:{connector_id}:{operation}"),
            "external_api",
            "connector_runtime",
            None,
        );
        Ok(json!({
            "connector_id": connector_id,
            "operation": operation,
            "data": raw,
            "sanitized_summary": wrapped,
            "idempotency_key": ledger_key,
        }))
    }

    /// Registers all declarative `conn.<provider>.<op>` tools from `builtin_manifests()`
    /// into `DefensiveToolRegistry`, forwarding `_approval_id` injected by `ActionExecutor`.
    pub fn register_tools(self: &Arc<Self>, registry: &DefensiveToolRegistry) {
        for manifest in builtin_manifests() {
            for spec in manifest.operations {
                let mgr = Arc::clone(self);
                let tool_name = spec.tool_name.clone();
                let cid = spec.connector_id.clone();
                let op = spec.operation.clone();
                let handler: ToolHandler = Arc::new(move |args: Value| {
                    let mgr = Arc::clone(&mgr);
                    let tool = tool_name.clone();
                    let cid = cid.clone();
                    let op = op.clone();
                    Box::pin(async move {
                        let aid = args
                            .get("_approval_id")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        mgr.invoke_operation_with_approval(&cid, &op, &args, aid.as_deref())
                            .await
                            .map_err(|e| ToolRegistryError::ExecutionFailed {
                                tool,
                                message: e.to_string(),
                            })
                    })
                });

                registry.register(
                    ToolDefinition {
                        name: spec.tool_name,
                        description: spec.description,
                        category: ToolCategory::Web,
                        execution_tier: if spec.is_write {
                            "MUTATING_EXTERNAL"
                        } else {
                            "READ_ONLY"
                        }
                        .to_string(),
                        risk_tier: spec.risk_tier,
                        timeout_seconds: 30.0,
                        requires_approval: spec.is_write,
                        parameters: spec.parameters,
                        required: spec.required,
                        enabled: true,
                        is_mcp: false,
                        mcp_server: None,
                    },
                    Some(handler),
                );
            }
        }
    }

    fn mark_connected_state(
        &self,
        connector_id: &str,
        status: &str,
        account_label: Option<String>,
    ) -> Result<ConnectorSummary, ConnectorError> {
        let mut guard = self.connectors.lock();
        let entry = guard
            .iter_mut()
            .find(|c| c.connector_id == connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        entry.enabled = true;
        entry.last_status = status.to_string();
        entry.last_checked_utc = Some(Utc::now().to_rfc3339());
        if let Some(lbl) = account_label {
            entry.account_label = Some(lbl);
        }
        let cloned = entry.clone();
        persist_connectors(&self.config_path, &guard);
        Ok(self.to_summary(cloned))
    }

    fn to_summary(&self, cfg: ConnectorConfig) -> ConnectorSummary {
        match self.oauth.load_token_raw(&cfg.connector_id, &self.vault) {
            Ok(ts) => {
                let expired = is_token_expired(&ts, 0);
                let has_refresh = ts
                    .refresh_token
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty());
                let reauth_required = expired && !has_refresh;
                ConnectorSummary {
                    connected: !reauth_required,
                    granted_scopes: ts.scopes,
                    expires_at_utc: ts.expires_at_utc,
                    has_refresh_token: has_refresh,
                    reauth_required,
                    config: cfg,
                }
            }
            Err(_) => ConnectorSummary {
                connected: false,
                granted_scopes: Vec::new(),
                expires_at_utc: None,
                has_refresh_token: false,
                reauth_required: false,
                config: cfg,
            },
        }
    }
}

fn default_connectors() -> Vec<ConnectorConfig> {
    builtin_manifests()
        .into_iter()
        .filter_map(|m| {
            let kind = match m.id.as_str() {
                "github" => Some(ConnectorKind::GitHub),
                "google_calendar" => Some(ConnectorKind::GoogleCalendar),
                "gmail" => Some(ConnectorKind::Gmail),
                "google_drive" => Some(ConnectorKind::GoogleDrive),
                "microsoft_graph" => Some(ConnectorKind::MicrosoftGraph),
                "slack" => Some(ConnectorKind::Slack),
                "notion" => Some(ConnectorKind::Notion),
                _ => None,
            }?;
            Some(ConnectorConfig {
                connector_id: m.id,
                kind,
                display_name: m.display_name,
                base_url: m.default_base_url,
                auth_endpoint: m.default_auth_endpoint,
                token_endpoint: m.default_token_endpoint,
                revocation_endpoint: m.default_revocation_endpoint,
                client_id: String::new(),
                scopes: m.default_scopes,
                enabled: false,
                read_only: true,
                permission_tier: ConnectorPermissionTier::ReadOnly,
                allowed_operations: Vec::new(),
                account_label: None,
                last_status: "disconnected".to_string(),
                last_checked_utc: None,
            })
        })
        .collect()
}

fn persist_connectors(path: &Path, list: &[ConnectorConfig]) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(list) {
        let _ = fs::write(path, json);
    }
}

fn validate_connector_url(raw_url: &str) -> Result<(), String> {
    let trimmed = raw_url.trim();
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("invalid URL: {e}"))?;
    match parsed.scheme() {
        "https" => Ok(()),
        "http" => {
            let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
            if matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]" | "::1") {
                Ok(())
            } else {
                Err("external connector endpoints must use HTTPS".to_string())
            }
        }
        other => Err(format!("unsupported scheme '{other}'")),
    }
}
