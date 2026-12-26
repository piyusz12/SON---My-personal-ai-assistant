//! Real Google Calendar v3 REST API connector (`calendarList`, `events` list & create).

use crate::oauth::{get_json_with_retry, ConnectorError};
use reqwest::Client;
use serde_json::{json, Value};
use son_telemetry::scrub_sensitive_text;
use std::time::Duration;

#[derive(Debug)]
pub struct GoogleCalendarClient {
    connector_id: String,
    base_url: String,
    http: Client,
}

impl GoogleCalendarClient {
    pub fn new(connector_id: impl Into<String>, base_url: impl Into<String>) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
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
            .get_json(
                &format!("{}/users/me/calendarList?maxResults=3", self.base_url),
                token,
            )
            .await?;
        let count = val
            .get("items")
            .and_then(|v| v.as_array())
            .map_or(0, Vec::len);
        let primary = val
            .get("items")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|c| c.get("id"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        Ok(json!({
            "connected": true,
            "calendars_visible": count,
            "account_label": primary,
        }))
    }

    pub async fn list_calendars(&self, token: &str) -> Result<Value, ConnectorError> {
        let val = self
            .get_json(&format!("{}/users/me/calendarList", self.base_url), token)
            .await?;
        let items: Vec<Value> = val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|c| {
                        json!({
                            "id": c.get("id"),
                            "summary": c.get("summary"),
                            "primary": c.get("primary").unwrap_or(&json!(false)),
                            "timeZone": c.get("timeZone"),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(json!({ "calendars": items }))
    }

    pub async fn list_events(
        &self,
        token: &str,
        calendar_id: &str,
        max_results: u32,
    ) -> Result<Value, ConnectorError> {
        self.list_events_paged(token, calendar_id, max_results, None)
            .await
    }

    pub async fn list_events_paged(
        &self,
        token: &str,
        calendar_id: &str,
        max_results: u32,
        page_token: Option<&str>,
    ) -> Result<Value, ConnectorError> {
        let cal: String = url::form_urlencoded::byte_serialize(
            if calendar_id.trim().is_empty() {
                "primary"
            } else {
                calendar_id.trim()
            }
            .as_bytes(),
        )
        .collect();
        let limit = max_results.clamp(1, 50);
        let mut url = format!(
            "{}/calendars/{cal}/events?maxResults={limit}&singleEvents=true&orderBy=startTime",
            self.base_url
        );
        if let Some(pt) = page_token.map(str::trim).filter(|s| !s.is_empty()) {
            let enc: String = url::form_urlencoded::byte_serialize(pt.as_bytes()).collect();
            url.push_str("&pageToken=");
            url.push_str(&enc);
        }
        let val = self.get_json(&url, token).await?;
        let events: Vec<Value> = val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|e| {
                        json!({
                            "id": e.get("id"),
                            "summary": e.get("summary"),
                            "start": e.get("start"),
                            "end": e.get("end"),
                            "status": e.get("status"),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(json!({
            "events": events,
            "next_page_token": val.get("nextPageToken").cloned().unwrap_or(Value::Null),
        }))
    }

    pub async fn create_event(
        &self,
        token: &str,
        calendar_id: &str,
        summary: &str,
        start_rfc3339: &str,
        end_rfc3339: &str,
        description: Option<&str>,
    ) -> Result<Value, ConnectorError> {
        let cal: String = url::form_urlencoded::byte_serialize(
            if calendar_id.trim().is_empty() {
                "primary"
            } else {
                calendar_id.trim()
            }
            .as_bytes(),
        )
        .collect();
        let url = format!("{}/calendars/{cal}/events", self.base_url);
        let mut payload = json!({
            "summary": summary,
            "start": { "dateTime": start_rfc3339 },
            "end": { "dateTime": end_rfc3339 },
        });
        if let Some(desc) = description {
            payload["description"] = json!(desc);
        }
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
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
            message: format!("Invalid Google Calendar JSON response: {e}"),
        })
    }

    async fn get_json(&self, url: &str, token: &str) -> Result<Value, ConnectorError> {
        get_json_with_retry(&self.http, &self.connector_id, url, token, &[]).await
    }
}
