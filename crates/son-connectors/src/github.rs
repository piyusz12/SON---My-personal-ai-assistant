//! Real GitHub REST API v3 connector (`GET /user`, `/user/repos`, `/repos/.../issues`, `POST .../issues`).

use crate::oauth::ConnectorError;
use reqwest::Client;
use serde_json::{json, Value};
use son_telemetry::scrub_sensitive_text;
use std::time::Duration;

#[derive(Debug)]
pub struct GitHubClient {
    connector_id: String,
    base_url: String,
    http: Client,
}

impl GitHubClient {
    pub fn new(connector_id: impl Into<String>, base_url: impl Into<String>) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            connector_id: connector_id.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http,
        }
    }

    pub async fn test_connection(&self, token: &str) -> Result<Value, ConnectorError> {
        let val = self
            .get_json(&format!("{}/user", self.base_url), token)
            .await?;
        let login = val
            .get("login")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        Ok(json!({
            "connected": true,
            "account_label": login,
            "name": val.get("name").cloned().unwrap_or(Value::Null),
        }))
    }

    pub async fn list_repos(&self, token: &str, per_page: u32) -> Result<Value, ConnectorError> {
        let limit = per_page.clamp(1, 50);
        let url = format!("{}/user/repos?per_page={limit}&sort=updated", self.base_url);
        let raw = self.get_json(&url, token).await?;
        let compact: Vec<Value> = raw
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|r| {
                        json!({
                            "full_name": r.get("full_name"),
                            "private": r.get("private"),
                            "html_url": r.get("html_url"),
                            "description": r.get("description"),
                            "updated_at": r.get("updated_at"),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(json!({ "repos": compact }))
    }

    pub async fn list_issues(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        state: &str,
    ) -> Result<Value, ConnectorError> {
        let clean_state = match state {
            "closed" | "all" => state,
            _ => "open",
        };
        let url = format!(
            "{}/repos/{owner}/{repo}/issues?state={clean_state}&per_page=20",
            self.base_url
        );
        let raw = self.get_json(&url, token).await?;
        let issues: Vec<Value> = raw
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|it| {
                        json!({
                            "number": it.get("number"),
                            "title": it.get("title"),
                            "state": it.get("state"),
                            "html_url": it.get("html_url"),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(json!({ "issues": issues }))
    }

    pub async fn create_issue(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        title: &str,
        body: Option<&str>,
    ) -> Result<Value, ConnectorError> {
        let url = format!("{}/repos/{owner}/{repo}/issues", self.base_url);
        let mut payload = json!({ "title": title });
        if let Some(b) = body {
            payload["body"] = json!(b);
        }
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("User-Agent", "SON-V5-Desktop")
            .header("Accept", "application/vnd.github+json")
            .json(&payload)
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
        serde_json::from_str(&text).map_err(|e| ConnectorError::ApiError {
            connector: self.connector_id.clone(),
            status,
            message: format!("Invalid GitHub JSON response: {e}"),
        })
    }

    async fn get_json(&self, url: &str, token: &str) -> Result<Value, ConnectorError> {
        let resp = self
            .http
            .get(url)
            .bearer_auth(token)
            .header("User-Agent", "SON-V5-Desktop")
            .header("Accept", "application/vnd.github+json")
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
        serde_json::from_str(&text).map_err(|e| ConnectorError::ApiError {
            connector: self.connector_id.clone(),
            status,
            message: format!("Invalid GitHub JSON response: {e}"),
        })
    }
}
