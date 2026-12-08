//! Official Gmail REST API v1 client (`users/me/profile`, `messages`, `messages/send`).

use crate::oauth::ConnectorError;
use crate::provider::ConnectorHttpHelper;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::{json, Value};

#[derive(Debug)]
pub struct GmailClient {
    http: ConnectorHttpHelper,
}

impl GmailClient {
    pub fn new(connector_id: impl Into<String>, base_url: impl Into<String>) -> Self {
        Self {
            http: ConnectorHttpHelper::new(connector_id, base_url),
        }
    }

    pub async fn test_connection(&self, token: &str) -> Result<Value, ConnectorError> {
        let url = format!("{}/users/me/profile", self.http.base_url);
        let prof = self.http.get_json(&url, token, &[]).await?;
        let email = prof
            .get("emailAddress")
            .and_then(|v| v.as_str())
            .unwrap_or("gmail_user");
        Ok(json!({
            "connected": true,
            "account_label": email,
            "messages_total": prof.get("messagesTotal"),
        }))
    }

    pub async fn list_messages(
        &self,
        token: &str,
        query: Option<&str>,
        max_results: u32,
    ) -> Result<Value, ConnectorError> {
        let cap = max_results.clamp(1, 50);
        let q_part = query
            .map(|q| url::form_urlencoded::byte_serialize(q.as_bytes()).collect::<String>())
            .unwrap_or_default();
        let url = if q_part.is_empty() {
            format!("{}/users/me/messages?maxResults={cap}", self.http.base_url)
        } else {
            format!(
                "{}/users/me/messages?maxResults={cap}&q={q_part}",
                self.http.base_url
            )
        };
        let raw = self.http.get_json(&url, token, &[]).await?;
        Ok(json!({
            "messages": raw.get("messages").cloned().unwrap_or_else(|| json!([])),
            "result_size_estimate": raw.get("resultSizeEstimate"),
        }))
    }

    pub async fn read_message(&self, token: &str, message_id: &str) -> Result<Value, ConnectorError> {
        let url = format!(
            "{}/users/me/messages/{}?format=metadata",
            self.http.base_url,
            message_id.trim()
        );
        self.http.get_json(&url, token, &[]).await
    }

    pub async fn send_message(
        &self,
        token: &str,
        to: &str,
        subject: &str,
        body: &str,
    ) -> Result<Value, ConnectorError> {
        let mime = format!(
            "To: {}\r\nSubject: {}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{}",
            to.trim(),
            subject.trim(),
            body
        );
        let raw_b64 = URL_SAFE_NO_PAD.encode(mime.as_bytes());
        let url = format!("{}/users/me/messages/send", self.http.base_url);
        let res = self
            .http
            .post_json(&url, token, &json!({ "raw": raw_b64 }), &[])
            .await?;
        Ok(json!({
            "message_id": res.get("id").cloned().unwrap_or(Value::Null),
            "thread_id": res.get("threadId").cloned().unwrap_or(Value::Null),
            "to": to.trim(),
            "subject": subject.trim(),
        }))
    }
}
