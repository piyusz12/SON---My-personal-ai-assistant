//! Official Notion REST API client (`users/me`, `search`, `pages/{id}`, `pages`).

use crate::oauth::ConnectorError;
use crate::provider::ConnectorHttpHelper;
use serde_json::{json, Value};

const NOTION_HEADERS: &[(&str, &str)] = &[("Notion-Version", "2022-06-28")];

#[derive(Debug)]
pub struct NotionClient {
    http: ConnectorHttpHelper,
}

impl NotionClient {
    pub fn new(connector_id: impl Into<String>, base_url: impl Into<String>) -> Self {
        Self {
            http: ConnectorHttpHelper::new(connector_id, base_url),
        }
    }

    pub async fn test_connection(&self, token: &str) -> Result<Value, ConnectorError> {
        let url = format!("{}/users/me", self.http.base_url);
        let res = self.http.get_json(&url, token, NOTION_HEADERS).await?;
        let label = res
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("notion_workspace");
        Ok(json!({ "connected": true, "account_label": label }))
    }

    pub async fn search(&self, token: &str, query: Option<&str>) -> Result<Value, ConnectorError> {
        let url = format!("{}/search", self.http.base_url);
        let mut body = json!({ "page_size": 25 });
        if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
            body["query"] = json!(q.trim());
        }
        let raw = self.http.post_json(&url, token, &body, NOTION_HEADERS).await?;
        Ok(json!({ "results": raw.get("results").cloned().unwrap_or_else(|| json!([])) }))
    }

    pub async fn get_page(&self, token: &str, page_id: &str) -> Result<Value, ConnectorError> {
        let seg: String = url::form_urlencoded::byte_serialize(page_id.trim().as_bytes()).collect();
        let url = format!("{}/pages/{seg}", self.http.base_url);
        self.http.get_json(&url, token, NOTION_HEADERS).await
    }

    pub async fn create_page(
        &self,
        token: &str,
        parent_page_id: &str,
        title: &str,
        content: Option<&str>,
    ) -> Result<Value, ConnectorError> {
        let url = format!("{}/pages", self.http.base_url);
        let mut children = Vec::new();
        if let Some(txt) = content.filter(|s| !s.trim().is_empty()) {
            children.push(json!({
                "object": "block",
                "type": "paragraph",
                "paragraph": {
                    "rich_text": [{ "type": "text", "text": { "content": txt } }]
                }
            }));
        }
        let res = self
            .http
            .post_json(
                &url,
                token,
                &json!({
                    "parent": { "page_id": parent_page_id.trim() },
                    "properties": {
                        "title": {
                            "title": [{ "text": { "content": title.trim() } }]
                        }
                    },
                    "children": children,
                }),
                NOTION_HEADERS,
            )
            .await?;
        Ok(json!({
            "page_id": res.get("id").cloned().unwrap_or(Value::Null),
            "url": res.get("url").cloned().unwrap_or(Value::Null),
            "title": title.trim(),
        }))
    }
}
