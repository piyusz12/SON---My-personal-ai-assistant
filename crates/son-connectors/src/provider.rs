//! Declarative Connector Provider contract, 3-tier scoped trust policy,
//! and shared authenticated HTTP helpers (`son-connectors::provider`).

use crate::oauth::{get_json_with_retry, ConnectorError};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use son_security::policy::RiskTier;
use son_telemetry::scrub_sensitive_text;
use son_tools::ToolParameterSpec;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;
use std::time::Duration;

static SHARED_CONNECTOR_HTTP: OnceLock<Client> = OnceLock::new();

/// Scoped permission tier governing external connector actions per user profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorPermissionTier {
    #[default]
    ReadOnly,
    AskEveryTime,
    AllowSpecificActions,
}

impl ConnectorPermissionTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::AskEveryTime => "ask_every_time",
            Self::AllowSpecificActions => "allow_specific_actions",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "read_only" | "readonly" => Some(Self::ReadOnly),
            "ask_every_time" | "ask" => Some(Self::AskEveryTime),
            "allow_specific_actions" | "scoped" => Some(Self::AllowSpecificActions),
            _ => None,
        }
    }
}

/// Declarative tool metadata descriptor for one connector operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectorOperationSpec {
    pub tool_name: String,
    pub connector_id: String,
    pub operation: String,
    pub description: String,
    pub is_write: bool,
    pub risk_tier: RiskTier,
    pub parameters: HashMap<String, ToolParameterSpec>,
    pub required: Vec<String>,
}

/// Complete declarative manifest for one built-in or plugin external connector provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectorManifest {
    pub id: String,
    pub display_name: String,
    pub default_base_url: String,
    pub default_auth_endpoint: String,
    pub default_token_endpoint: String,
    pub default_revocation_endpoint: Option<String>,
    pub default_scopes: Vec<String>,
    pub operations: Vec<ConnectorOperationSpec>,
}

pub type BoxProviderFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Value, ConnectorError>> + Send + 'a>>;

/// Uniform abstraction implemented by external service provider adapters.
pub trait ConnectorProvider: Send + Sync {
    fn manifest(&self) -> ConnectorManifest;
    fn test_connection<'a>(&'a self, token: &'a str) -> BoxProviderFuture<'a>;
    fn invoke<'a>(&'a self, operation: &'a str, args: &'a Value, token: &'a str) -> BoxProviderFuture<'a>;
}

/// Shared HTTP client helper used by Gmail, Google Drive, Microsoft Graph, Slack, and Notion clients.
#[derive(Debug, Clone)]
pub struct ConnectorHttpHelper {
    pub connector_id: String,
    pub base_url: String,
    pub http: Client,
}

impl ConnectorHttpHelper {
    pub fn new(connector_id: impl Into<String>, base_url: impl Into<String>) -> Self {
        let http = SHARED_CONNECTOR_HTTP
            .get_or_init(|| {
                Client::builder()
                    .timeout(Duration::from_secs(30))
                    .connect_timeout(Duration::from_secs(10))
                    .redirect(reqwest::redirect::Policy::none())
                    .pool_max_idle_per_host(8)
                    .build()
                    .unwrap_or_default()
            })
            .clone();
        Self {
            connector_id: connector_id.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http,
        }
    }

    pub async fn get_json(
        &self,
        url: &str,
        token: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<Value, ConnectorError> {
        get_json_with_retry(&self.http, &self.connector_id, url, token, extra_headers).await
    }

    pub async fn post_json(
        &self,
        url: &str,
        token: &str,
        payload: &Value,
        extra_headers: &[(&str, &str)],
    ) -> Result<Value, ConnectorError> {
        let mut req = self.http.post(url).bearer_auth(token).json(payload);
        for (k, v) in extra_headers {
            req = req.header(*k, *v);
        }
        let resp = req.send().await.map_err(|e| ConnectorError::Network {
            connector: self.connector_id.clone(),
            message: scrub_sensitive_text(&e.to_string()),
        })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if status >= 400 {
            return Err(ConnectorError::ApiError {
                connector: self.connector_id.clone(),
                status,
                message: scrub_sensitive_text(&text),
            });
        }
        if text.trim().is_empty() {
            return Ok(serde_json::json!({ "ok": true, "status": status }));
        }
        serde_json::from_str(&text).map_err(|e| ConnectorError::ApiError {
            connector: self.connector_id.clone(),
            status,
            message: format!("Invalid JSON response: {e}"),
        })
    }

    pub async fn post_multipart_related(
        &self,
        url: &str,
        token: &str,
        metadata: &Value,
        content_type: &str,
        body_text: &str,
    ) -> Result<Value, ConnectorError> {
        let boundary = format!("son_boundary_{}", uuid::Uuid::new_v4().simple());
        let meta_json = serde_json::to_string(metadata).unwrap_or_else(|_| "{}".to_string());
        let safe_ct = content_type.replace(['\r', '\n'], "");
        let multipart_body = format!(
            "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta_json}\r\n--{boundary}\r\nContent-Type: {safe_ct}\r\n\r\n{body_text}\r\n--{boundary}--\r\n"
        );
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .header(
                reqwest::header::CONTENT_TYPE,
                format!("multipart/related; boundary={boundary}"),
            )
            .body(multipart_body)
            .send()
            .await
            .map_err(|e| ConnectorError::Network {
                connector: self.connector_id.clone(),
                message: scrub_sensitive_text(&e.to_string()),
            })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if status >= 400 {
            return Err(ConnectorError::ApiError {
                connector: self.connector_id.clone(),
                status,
                message: scrub_sensitive_text(&text),
            });
        }
        if text.trim().is_empty() {
            return Ok(serde_json::json!({ "ok": true, "status": status }));
        }
        serde_json::from_str(&text).map_err(|e| ConnectorError::ApiError {
            connector: self.connector_id.clone(),
            status,
            message: format!("Invalid JSON response: {e}"),
        })
    }
}

pub(crate) fn param(ty: &str, desc: &str) -> ToolParameterSpec {
    ToolParameterSpec {
        param_type: ty.to_string(),
        description: desc.to_string(),
        default: None,
        enum_values: None,
        items: None,
    }
}

/// Complete declarative catalog of all built-in V6.0 connectors and their operations.
pub fn builtin_manifests() -> Vec<ConnectorManifest> {
    vec![
        ConnectorManifest {
            id: "github".to_string(),
            display_name: "GitHub".to_string(),
            default_base_url: "https://api.github.com".to_string(),
            default_auth_endpoint: "https://github.com/login/oauth/authorize".to_string(),
            default_token_endpoint: "https://github.com/login/oauth/access_token".to_string(),
            default_revocation_endpoint: None,
            default_scopes: vec!["read:user".to_string(), "repo".to_string()],
            operations: vec![
                op("conn.github.list_repos", "github", "list_repos", "List accessible GitHub repositories.", false, RiskTier::Low,
                    HashMap::from([("per_page".into(), param("integer", "Max repos (1-50)."))]), vec![]),
                op("conn.github.list_issues", "github", "list_issues", "List GitHub issues for a repository.", false, RiskTier::Low,
                    HashMap::from([("owner".into(), param("string", "Repo owner")), ("repo".into(), param("string", "Repo name")), ("state".into(), param("string", "open|closed|all"))]),
                    vec!["owner".into(), "repo".into()]),
                op("conn.github.create_issue", "github", "create_issue", "Create a GitHub issue (requires approval / write policy).", true, RiskTier::High,
                    HashMap::from([("owner".into(), param("string", "Repo owner")), ("repo".into(), param("string", "Repo name")), ("title".into(), param("string", "Issue title")), ("body".into(), param("string", "Issue body"))]),
                    vec!["owner".into(), "repo".into(), "title".into()]),
            ],
        },
        ConnectorManifest {
            id: "google_calendar".to_string(),
            display_name: "Google Calendar".to_string(),
            default_base_url: "https://www.googleapis.com/calendar/v3".to_string(),
            default_auth_endpoint: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
            default_token_endpoint: "https://oauth2.googleapis.com/token".to_string(),
            default_revocation_endpoint: Some("https://oauth2.googleapis.com/revoke".to_string()),
            default_scopes: vec![
                "https://www.googleapis.com/auth/calendar.readonly".to_string(),
                "https://www.googleapis.com/auth/calendar.events".to_string(),
            ],
            operations: vec![
                op("conn.google_calendar.list_calendars", "google_calendar", "list_calendars", "List accessible Google Calendars.", false, RiskTier::Low, HashMap::new(), vec![]),
                op("conn.google_calendar.list_events", "google_calendar", "list_events", "List upcoming calendar events.", false, RiskTier::Low,
                    HashMap::from([("calendar_id".into(), param("string", "Calendar ID")), ("max_results".into(), param("integer", "Max events"))]), vec![]),
                op("conn.google_calendar.create_event", "google_calendar", "create_event", "Create a Google Calendar event (write action).", true, RiskTier::High,
                    HashMap::from([("calendar_id".into(), param("string", "Calendar ID")), ("summary".into(), param("string", "Event summary")), ("start".into(), param("string", "RFC3339 start")), ("end".into(), param("string", "RFC3339 end"))]),
                    vec!["summary".into(), "start".into(), "end".into()]),
            ],
        },
        ConnectorManifest {
            id: "gmail".to_string(),
            display_name: "Gmail".to_string(),
            default_base_url: "https://gmail.googleapis.com/gmail/v1".to_string(),
            default_auth_endpoint: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
            default_token_endpoint: "https://oauth2.googleapis.com/token".to_string(),
            default_revocation_endpoint: Some("https://oauth2.googleapis.com/revoke".to_string()),
            default_scopes: vec![
                "https://www.googleapis.com/auth/gmail.readonly".to_string(),
                "https://www.googleapis.com/auth/gmail.send".to_string(),
            ],
            operations: vec![
                op("conn.gmail.list_messages", "gmail", "list_messages", "List recent Gmail message IDs & snippets.", false, RiskTier::Low,
                    HashMap::from([("query".into(), param("string", "Gmail search query")), ("max_results".into(), param("integer", "Max messages"))]), vec![]),
                op("conn.gmail.read_message", "gmail", "read_message", "Read one Gmail message metadata/snippet by ID.", false, RiskTier::Low,
                    HashMap::from([("message_id".into(), param("string", "Gmail message ID"))]), vec!["message_id".into()]),
                op("conn.gmail.send_message", "gmail", "send_message", "Send an email via Gmail (requires explicit approval).", true, RiskTier::High,
                    HashMap::from([("to".into(), param("string", "Recipient email")), ("subject".into(), param("string", "Subject")), ("body".into(), param("string", "Message body"))]),
                    vec!["to".into(), "subject".into(), "body".into()]),
            ],
        },
        ConnectorManifest {
            id: "google_drive".to_string(),
            display_name: "Google Drive".to_string(),
            default_base_url: "https://www.googleapis.com/drive/v3".to_string(),
            default_auth_endpoint: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
            default_token_endpoint: "https://oauth2.googleapis.com/token".to_string(),
            default_revocation_endpoint: Some("https://oauth2.googleapis.com/revoke".to_string()),
            default_scopes: vec!["https://www.googleapis.com/auth/drive.file".to_string()],
            operations: vec![
                op("conn.google_drive.list_files", "google_drive", "list_files", "List files in Google Drive.", false, RiskTier::Low,
                    HashMap::from([("query".into(), param("string", "Drive query filter")), ("page_size".into(), param("integer", "Max files"))]), vec![]),
                op("conn.google_drive.read_metadata", "google_drive", "read_metadata", "Read Drive file metadata by file_id.", false, RiskTier::Low,
                    HashMap::from([("file_id".into(), param("string", "Drive file ID"))]), vec!["file_id".into()]),
                op("conn.google_drive.upload_text_file", "google_drive", "upload_text_file", "Create/upload a Drive document.", true, RiskTier::High,
                    HashMap::from([("name".into(), param("string", "File name")), ("content".into(), param("string", "Text content")), ("mime_type".into(), param("string", "MIME type"))]),
                    vec!["name".into(), "content".into()]),
            ],
        },
        ConnectorManifest {
            id: "microsoft_graph".to_string(),
            display_name: "Microsoft 365 (Graph)".to_string(),
            default_base_url: "https://graph.microsoft.com/v1.0".to_string(),
            default_auth_endpoint: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize".to_string(),
            default_token_endpoint: "https://login.microsoftonline.com/common/oauth2/v2.0/token".to_string(),
            default_revocation_endpoint: None,
            default_scopes: vec!["User.Read".into(), "Mail.ReadWrite".into(), "Calendars.ReadWrite".into(), "Files.ReadWrite".into()],
            operations: vec![
                op("conn.microsoft_graph.list_messages", "microsoft_graph", "list_messages", "List Outlook messages via Microsoft Graph.", false, RiskTier::Low,
                    HashMap::from([("top".into(), param("integer", "Max messages"))]), vec![]),
                op("conn.microsoft_graph.list_events", "microsoft_graph", "list_events", "List Outlook calendar events via Microsoft Graph.", false, RiskTier::Low,
                    HashMap::from([("top".into(), param("integer", "Max events"))]), vec![]),
                op("conn.microsoft_graph.list_drive_items", "microsoft_graph", "list_drive_items", "List OneDrive root items.", false, RiskTier::Low, HashMap::new(), vec![]),
                op("conn.microsoft_graph.send_mail", "microsoft_graph", "send_mail", "Send email via Microsoft Graph (requires approval).", true, RiskTier::High,
                    HashMap::from([("to".into(), param("string", "Recipient email")), ("subject".into(), param("string", "Subject")), ("body".into(), param("string", "Email body"))]),
                    vec!["to".into(), "subject".into(), "body".into()]),
                op("conn.microsoft_graph.create_event", "microsoft_graph", "create_event", "Create Outlook calendar event (requires approval).", true, RiskTier::High,
                    HashMap::from([("subject".into(), param("string", "Event subject")), ("start".into(), param("string", "ISO start")), ("end".into(), param("string", "ISO end"))]),
                    vec!["subject".into(), "start".into(), "end".into()]),
            ],
        },
        ConnectorManifest {
            id: "slack".to_string(),
            display_name: "Slack".to_string(),
            default_base_url: "https://slack.com/api".to_string(),
            default_auth_endpoint: "https://slack.com/oauth/v2/authorize".to_string(),
            default_token_endpoint: "https://slack.com/api/oauth.v2.access".to_string(),
            default_revocation_endpoint: Some("https://slack.com/api/auth.revoke".to_string()),
            default_scopes: vec!["channels:read".into(), "channels:history".into(), "chat:write".into()],
            operations: vec![
                op("conn.slack.list_channels", "slack", "list_channels", "List Slack channels.", false, RiskTier::Low, HashMap::new(), vec![]),
                op("conn.slack.list_messages", "slack", "list_messages", "Read recent messages from a Slack channel.", false, RiskTier::Low,
                    HashMap::from([("channel".into(), param("string", "Slack channel ID")), ("limit".into(), param("integer", "Max messages"))]),
                    vec!["channel".into()]),
                op("conn.slack.post_message", "slack", "post_message", "Post a Slack message (requires approval).", true, RiskTier::High,
                    HashMap::from([("channel".into(), param("string", "Channel ID")), ("text".into(), param("string", "Message text"))]),
                    vec!["channel".into(), "text".into()]),
            ],
        },
        ConnectorManifest {
            id: "notion".to_string(),
            display_name: "Notion".to_string(),
            default_base_url: "https://api.notion.com/v1".to_string(),
            default_auth_endpoint: "https://api.notion.com/v1/oauth/authorize".to_string(),
            default_token_endpoint: "https://api.notion.com/v1/oauth/token".to_string(),
            default_revocation_endpoint: None,
            default_scopes: vec!["read_content".into(), "insert_content".into()],
            operations: vec![
                op("conn.notion.search", "notion", "search", "Search Notion pages and databases.", false, RiskTier::Low,
                    HashMap::from([("query".into(), param("string", "Search query"))]), vec![]),
                op("conn.notion.get_page", "notion", "get_page", "Fetch metadata for a Notion page.", false, RiskTier::Low,
                    HashMap::from([("page_id".into(), param("string", "Notion page UUID"))]), vec!["page_id".into()]),
                op("conn.notion.create_page", "notion", "create_page", "Create a new page inside Notion (requires approval).", true, RiskTier::High,
                    HashMap::from([("parent_page_id".into(), param("string", "Parent page or database ID")), ("title".into(), param("string", "Page title")), ("content".into(), param("string", "Initial paragraph"))]),
                    vec!["parent_page_id".into(), "title".into()]),
            ],
        },
    ]
}

#[allow(clippy::too_many_arguments)]
fn op(
    tool_name: &str,
    connector_id: &str,
    operation: &str,
    description: &str,
    is_write: bool,
    risk_tier: RiskTier,
    parameters: HashMap<String, ToolParameterSpec>,
    required: Vec<String>,
) -> ConnectorOperationSpec {
    ConnectorOperationSpec {
        tool_name: tool_name.to_string(),
        connector_id: connector_id.to_string(),
        operation: operation.to_string(),
        description: description.to_string(),
        is_write,
        risk_tier,
        parameters,
        required,
    }
}
