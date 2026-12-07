//! Profile-scoped external service connector manager, DPAPI OAuth governance,
//! and `DefensiveToolRegistry` registration (`Phase 4` & `Phase 5`).

use crate::github::GitHubClient;
use crate::google_calendar::GoogleCalendarClient;
use crate::oauth::{ConnectorError, OAuthFlowManager, OAuthPkceRequest};
use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_security::policy::RiskTier;
use son_security::wrap_untrusted_content;
use son_tools::{
    DefensiveToolRegistry, ToolCategory, ToolDefinition, ToolHandler, ToolParameterSpec,
    ToolRegistryError,
};
use son_windows::DpapiSecretVault;
use std::collections::HashMap;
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
}

impl ConnectorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GoogleCalendar => "google_calendar",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::GitHub => "https://api.github.com",
            Self::GoogleCalendar => "https://www.googleapis.com/calendar/v3",
        }
    }

    pub fn default_auth_endpoint(self) -> &'static str {
        match self {
            Self::GitHub => "https://github.com/login/oauth/authorize",
            Self::GoogleCalendar => "https://accounts.google.com/o/oauth2/v2/auth",
        }
    }

    pub fn default_token_endpoint(self) -> &'static str {
        match self {
            Self::GitHub => "https://github.com/login/oauth/access_token",
            Self::GoogleCalendar => "https://oauth2.googleapis.com/token",
        }
    }

    pub fn default_scopes(self) -> Vec<String> {
        match self {
            Self::GitHub => vec!["read:user".to_string(), "repo".to_string()],
            Self::GoogleCalendar => vec![
                "https://www.googleapis.com/auth/calendar.readonly".to_string(),
                "https://www.googleapis.com/auth/calendar.events".to_string(),
            ],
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
    pub client_id: String,
    pub scopes: Vec<String>,
    pub enabled: bool,
    pub read_only: bool,
    pub account_label: Option<String>,
    pub last_status: String,
    pub last_checked_utc: Option<String>,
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
            client_id: String::new(),
            scopes: ConnectorKind::GitHub.default_scopes(),
            enabled: false,
            read_only: true,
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
}

/// Profile-scoped external service connector manager.
#[derive(Debug)]
pub struct ConnectorManager {
    config_path: PathBuf,
    vault: Arc<DpapiSecretVault>,
    oauth: OAuthFlowManager,
    connectors: Mutex<Vec<ConnectorConfig>>,
}

impl ConnectorManager {
    pub fn open(profile_root: &Path, vault: Arc<DpapiSecretVault>) -> Self {
        let dir = profile_root.join("connectors");
        let _ = fs::create_dir_all(&dir);
        let config_path = dir.join("connectors.json");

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
        }
        persist_connectors(&config_path, &list);

        Self {
            config_path,
            vault,
            oauth: OAuthFlowManager::new(),
            connectors: Mutex::new(list),
        }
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
        cfg: ConnectorConfig,
    ) -> Result<ConnectorSummary, ConnectorError> {
        if cfg.connector_id.trim().is_empty() {
            return Err(ConnectorError::Unavailable(
                "connector_id cannot be empty".to_string(),
            ));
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
        let token = self.oauth.load_token(connector_id, &self.vault)?;
        let res = match cfg.kind {
            ConnectorKind::GitHub => {
                let gh = GitHubClient::new(connector_id, &cfg.base_url);
                gh.test_connection(&token.access_token).await?
            }
            ConnectorKind::GoogleCalendar => {
                let gc = GoogleCalendarClient::new(connector_id, &cfg.base_url);
                gc.test_connection(&token.access_token).await?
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
        let cfg = self
            .get_connector(connector_id)
            .ok_or_else(|| ConnectorError::Unavailable(connector_id.to_string()))?;
        if !cfg.enabled {
            return Err(ConnectorError::Unavailable(connector_id.to_string()));
        }
        let is_write = matches!(operation, "create_issue" | "create_event");
        if is_write && cfg.read_only {
            return Err(ConnectorError::ReadOnlyViolation(connector_id.to_string()));
        }
        let token = self.oauth.load_token(connector_id, &self.vault)?;

        let raw = match (cfg.kind, operation) {
            (ConnectorKind::GitHub, "list_repos") => {
                let per_page = args.get("per_page").and_then(|v| v.as_u64()).unwrap_or(15) as u32;
                GitHubClient::new(connector_id, &cfg.base_url)
                    .list_repos(&token.access_token, per_page)
                    .await?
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
                GitHubClient::new(connector_id, &cfg.base_url)
                    .list_issues(&token.access_token, owner, repo, state)
                    .await?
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
                    .await?
            }
            (ConnectorKind::GoogleCalendar, "list_calendars") => {
                GoogleCalendarClient::new(connector_id, &cfg.base_url)
                    .list_calendars(&token.access_token)
                    .await?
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
                GoogleCalendarClient::new(connector_id, &cfg.base_url)
                    .list_events(&token.access_token, cal_id, max_res)
                    .await?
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
                    .await?
            }
            _ => {
                return Err(ConnectorError::Unavailable(format!(
                    "{connector_id}.{operation}"
                )));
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
        }))
    }

    /// Registers `conn.github.*` and `conn.google_calendar.*` tools into `DefensiveToolRegistry`.
    pub fn register_tools(self: &Arc<Self>, registry: &DefensiveToolRegistry) {
        let specs = vec![
            (
                "conn.github.list_repos",
                "List GitHub repositories accessible to the connected account.",
                RiskTier::Low,
                false,
                HashMap::from([(
                    "per_page".to_string(),
                    param("integer", "Maximum repositories to return (1-50)."),
                )]),
                vec![],
                "github",
                "list_repos",
            ),
            (
                "conn.github.list_issues",
                "List GitHub issues for a repository.",
                RiskTier::Low,
                false,
                HashMap::from([
                    ("owner".to_string(), param("string", "Repository owner")),
                    ("repo".to_string(), param("string", "Repository name")),
                    ("state".to_string(), param("string", "open, closed, or all")),
                ]),
                vec!["owner".to_string(), "repo".to_string()],
                "github",
                "list_issues",
            ),
            (
                "conn.github.create_issue",
                "Create a new GitHub issue (requires approval and write-enabled connector).",
                RiskTier::Medium,
                true,
                HashMap::from([
                    ("owner".to_string(), param("string", "Repository owner")),
                    ("repo".to_string(), param("string", "Repository name")),
                    ("title".to_string(), param("string", "Issue title")),
                    ("body".to_string(), param("string", "Issue markdown body")),
                ]),
                vec!["owner".to_string(), "repo".to_string(), "title".to_string()],
                "github",
                "create_issue",
            ),
            (
                "conn.google_calendar.list_calendars",
                "List Google Calendars visible to the connected account.",
                RiskTier::Low,
                false,
                HashMap::new(),
                vec![],
                "google_calendar",
                "list_calendars",
            ),
            (
                "conn.google_calendar.list_events",
                "List upcoming events on a Google Calendar.",
                RiskTier::Low,
                false,
                HashMap::from([
                    (
                        "calendar_id".to_string(),
                        param("string", "Calendar ID (default primary)"),
                    ),
                    (
                        "max_results".to_string(),
                        param("integer", "Max events (1-50)"),
                    ),
                ]),
                vec![],
                "google_calendar",
                "list_events",
            ),
            (
                "conn.google_calendar.create_event",
                "Create a calendar event (requires approval and write-enabled connector).",
                RiskTier::Medium,
                true,
                HashMap::from([
                    (
                        "calendar_id".to_string(),
                        param("string", "Calendar ID (default primary)"),
                    ),
                    ("summary".to_string(), param("string", "Event title")),
                    (
                        "start".to_string(),
                        param("string", "Start time in RFC 3339 format"),
                    ),
                    (
                        "end".to_string(),
                        param("string", "End time in RFC 3339 format"),
                    ),
                    (
                        "description".to_string(),
                        param("string", "Optional description"),
                    ),
                ]),
                vec![
                    "summary".to_string(),
                    "start".to_string(),
                    "end".to_string(),
                ],
                "google_calendar",
                "create_event",
            ),
        ];

        for (name, desc, risk, approval, params, req, conn_id, op_name) in specs {
            let mgr = Arc::clone(self);
            let tool_name = name.to_string();
            let cid = conn_id.to_string();
            let op = op_name.to_string();
            let handler: ToolHandler = Arc::new(move |args: Value| {
                let mgr = Arc::clone(&mgr);
                let tool = tool_name.clone();
                let cid = cid.clone();
                let op = op.clone();
                Box::pin(async move {
                    mgr.invoke_operation(&cid, &op, &args).await.map_err(|e| {
                        ToolRegistryError::ExecutionFailed {
                            tool,
                            message: e.to_string(),
                        }
                    })
                })
            });

            registry.register(
                ToolDefinition {
                    name: name.to_string(),
                    description: desc.to_string(),
                    category: ToolCategory::Web,
                    execution_tier: if approval {
                        "MUTATING_EXTERNAL"
                    } else {
                        "READ_ONLY"
                    }
                    .to_string(),
                    risk_tier: risk,
                    timeout_seconds: 30.0,
                    requires_approval: approval,
                    parameters: params,
                    required: req,
                    enabled: true,
                    is_mcp: false,
                    mcp_server: None,
                },
                Some(handler),
            );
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
        match self.oauth.load_token(&cfg.connector_id, &self.vault) {
            Ok(ts) => ConnectorSummary {
                connected: true,
                granted_scopes: ts.scopes,
                expires_at_utc: ts.expires_at_utc,
                config: cfg,
            },
            Err(_) => ConnectorSummary {
                connected: false,
                granted_scopes: Vec::new(),
                expires_at_utc: None,
                config: cfg,
            },
        }
    }
}

fn param(ty: &str, desc: &str) -> ToolParameterSpec {
    ToolParameterSpec {
        param_type: ty.to_string(),
        description: desc.to_string(),
        default: None,
        enum_values: None,
        items: None,
    }
}

fn default_connectors() -> Vec<ConnectorConfig> {
    vec![
        ConnectorConfig {
            connector_id: "github".to_string(),
            kind: ConnectorKind::GitHub,
            display_name: "GitHub".to_string(),
            base_url: ConnectorKind::GitHub.default_base_url().to_string(),
            auth_endpoint: ConnectorKind::GitHub.default_auth_endpoint().to_string(),
            token_endpoint: ConnectorKind::GitHub.default_token_endpoint().to_string(),
            client_id: String::new(),
            scopes: ConnectorKind::GitHub.default_scopes(),
            enabled: false,
            read_only: true,
            account_label: None,
            last_status: "disconnected".to_string(),
            last_checked_utc: None,
        },
        ConnectorConfig {
            connector_id: "google_calendar".to_string(),
            kind: ConnectorKind::GoogleCalendar,
            display_name: "Google Calendar".to_string(),
            base_url: ConnectorKind::GoogleCalendar.default_base_url().to_string(),
            auth_endpoint: ConnectorKind::GoogleCalendar
                .default_auth_endpoint()
                .to_string(),
            token_endpoint: ConnectorKind::GoogleCalendar
                .default_token_endpoint()
                .to_string(),
            client_id: String::new(),
            scopes: ConnectorKind::GoogleCalendar.default_scopes(),
            enabled: false,
            read_only: true,
            account_label: None,
            last_status: "disconnected".to_string(),
            last_checked_utc: None,
        },
    ]
}

fn persist_connectors(path: &Path, list: &[ConnectorConfig]) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(list) {
        let _ = fs::write(path, json);
    }
}
