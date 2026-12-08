//! Official Microsoft Graph v1.0 client (Mail, Calendar, OneDrive).

use crate::oauth::ConnectorError;
use crate::provider::ConnectorHttpHelper;
use serde_json::{json, Value};

#[derive(Debug)]
pub struct MicrosoftGraphClient {
    http: ConnectorHttpHelper,
}

impl MicrosoftGraphClient {
    pub fn new(connector_id: impl Into<String>, base_url: impl Into<String>) -> Self {
        Self {
            http: ConnectorHttpHelper::new(connector_id, base_url),
        }
    }

    pub async fn test_connection(&self, token: &str) -> Result<Value, ConnectorError> {
        let url = format!("{}/me", self.http.base_url);
        let me = self.http.get_json(&url, token, &[]).await?;
        let label = me
            .get("userPrincipalName")
            .or_else(|| me.get("mail"))
            .or_else(|| me.get("displayName"))
            .and_then(|v| v.as_str())
            .unwrap_or("ms_user");
        Ok(json!({ "connected": true, "account_label": label }))
    }

    pub async fn list_messages(&self, token: &str, top: u32) -> Result<Value, ConnectorError> {
        let cap = top.clamp(1, 50);
        let url = format!("{}/me/messages?$top={cap}", self.http.base_url);
        let raw = self.http.get_json(&url, token, &[]).await?;
        Ok(json!({ "messages": raw.get("value").cloned().unwrap_or_else(|| json!([])) }))
    }

    pub async fn list_events(&self, token: &str, top: u32) -> Result<Value, ConnectorError> {
        let cap = top.clamp(1, 50);
        let url = format!("{}/me/events?$top={cap}", self.http.base_url);
        let raw = self.http.get_json(&url, token, &[]).await?;
        Ok(json!({ "events": raw.get("value").cloned().unwrap_or_else(|| json!([])) }))
    }

    pub async fn list_drive_items(&self, token: &str) -> Result<Value, ConnectorError> {
        let url = format!("{}/me/drive/root/children", self.http.base_url);
        let raw = self.http.get_json(&url, token, &[]).await?;
        Ok(json!({ "items": raw.get("value").cloned().unwrap_or_else(|| json!([])) }))
    }

    pub async fn send_mail(
        &self,
        token: &str,
        to: &str,
        subject: &str,
        body: &str,
    ) -> Result<Value, ConnectorError> {
        let url = format!("{}/me/sendMail", self.http.base_url);
        let res = self
            .http
            .post_json(
                &url,
                token,
                &json!({
                    "message": {
                        "subject": subject.trim(),
                        "body": { "contentType": "Text", "content": body },
                        "toRecipients": [{ "emailAddress": { "address": to.trim() } }]
                    },
                    "saveToSentItems": true
                }),
                &[],
            )
            .await?;
        Ok(json!({
            "id": res.get("id").cloned().unwrap_or_else(|| json!(format!("msmail_{}", uuid::Uuid::new_v4().simple()))),
            "to": to.trim(),
            "subject": subject.trim(),
        }))
    }

    pub async fn create_event(
        &self,
        token: &str,
        subject: &str,
        start: &str,
        end: &str,
    ) -> Result<Value, ConnectorError> {
        let url = format!("{}/me/events", self.http.base_url);
        let res = self
            .http
            .post_json(
                &url,
                token,
                &json!({
                    "subject": subject.trim(),
                    "start": { "dateTime": start.trim(), "timeZone": "UTC" },
                    "end": { "dateTime": end.trim(), "timeZone": "UTC" }
                }),
                &[],
            )
            .await?;
        Ok(json!({
            "id": res.get("id").cloned().unwrap_or(Value::Null),
            "subject": res.get("subject").cloned().unwrap_or_else(|| json!(subject)),
        }))
    }
}
