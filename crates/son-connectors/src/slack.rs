//! Official Slack Web API client (`auth.test`, `conversations.list`, `conversations.history`, `chat.postMessage`).

use crate::oauth::ConnectorError;
use crate::provider::ConnectorHttpHelper;
use serde_json::{json, Value};

#[derive(Debug)]
pub struct SlackClient {
    http: ConnectorHttpHelper,
}

impl SlackClient {
    pub fn new(connector_id: impl Into<String>, base_url: impl Into<String>) -> Self {
        Self {
            http: ConnectorHttpHelper::new(connector_id, base_url),
        }
    }

    pub async fn test_connection(&self, token: &str) -> Result<Value, ConnectorError> {
        let url = format!("{}/auth.test", self.http.base_url);
        let res = self.http.post_json(&url, token, &json!({}), &[]).await?;
        let label = res
            .get("user")
            .or_else(|| res.get("team"))
            .and_then(|v| v.as_str())
            .unwrap_or("slack_user");
        Ok(json!({ "connected": res.get("ok").and_then(|v| v.as_bool()).unwrap_or(true), "account_label": label }))
    }

    pub async fn list_channels(&self, token: &str) -> Result<Value, ConnectorError> {
        let url = format!("{}/conversations.list?limit=50", self.http.base_url);
        let raw = self.http.get_json(&url, token, &[]).await?;
        Ok(json!({ "channels": raw.get("channels").cloned().unwrap_or_else(|| json!([])) }))
    }

    pub async fn list_messages(
        &self,
        token: &str,
        channel: &str,
        limit: u32,
    ) -> Result<Value, ConnectorError> {
        let cap = limit.clamp(1, 50);
        let url = format!(
            "{}/conversations.history?channel={}&limit={cap}",
            self.http.base_url,
            channel.trim()
        );
        let raw = self.http.get_json(&url, token, &[]).await?;
        Ok(json!({ "messages": raw.get("messages").cloned().unwrap_or_else(|| json!([])) }))
    }

    pub async fn post_message(
        &self,
        token: &str,
        channel: &str,
        text: &str,
    ) -> Result<Value, ConnectorError> {
        let url = format!("{}/chat.postMessage", self.http.base_url);
        let res = self
            .http
            .post_json(
                &url,
                token,
                &json!({ "channel": channel.trim(), "text": text }),
                &[],
            )
            .await?;
        Ok(json!({
            "ts": res.get("ts").cloned().unwrap_or(Value::Null),
            "channel": res.get("channel").cloned().unwrap_or_else(|| json!(channel)),
        }))
    }
}
