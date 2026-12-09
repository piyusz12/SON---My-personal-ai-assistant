//! Official Google Drive API v3 client (`about`, `files`, create document).

use crate::oauth::ConnectorError;
use crate::provider::ConnectorHttpHelper;
use serde_json::{json, Value};

#[derive(Debug)]
pub struct GoogleDriveClient {
    http: ConnectorHttpHelper,
}

impl GoogleDriveClient {
    pub fn new(connector_id: impl Into<String>, base_url: impl Into<String>) -> Self {
        Self {
            http: ConnectorHttpHelper::new(connector_id, base_url),
        }
    }

    pub async fn test_connection(&self, token: &str) -> Result<Value, ConnectorError> {
        let url = format!("{}/about?fields=user", self.http.base_url);
        let about = self.http.get_json(&url, token, &[]).await?;
        let user = about
            .pointer("/user/emailAddress")
            .and_then(|v| v.as_str())
            .or_else(|| about.pointer("/user/displayName").and_then(|v| v.as_str()))
            .unwrap_or("drive_user");
        Ok(json!({ "connected": true, "account_label": user }))
    }

    pub async fn list_files(
        &self,
        token: &str,
        query: Option<&str>,
        page_size: u32,
    ) -> Result<Value, ConnectorError> {
        let cap = page_size.clamp(1, 50);
        let q_part = query
            .map(|q| url::form_urlencoded::byte_serialize(q.as_bytes()).collect::<String>())
            .unwrap_or_default();
        let url = if q_part.is_empty() {
            format!(
                "{}/files?pageSize={cap}&fields=files(id,name,mimeType,modifiedTime,webViewLink)",
                self.http.base_url
            )
        } else {
            format!(
                "{}/files?pageSize={cap}&q={q_part}&fields=files(id,name,mimeType,modifiedTime,webViewLink)",
                self.http.base_url
            )
        };
        let raw = self.http.get_json(&url, token, &[]).await?;
        Ok(json!({ "files": raw.get("files").cloned().unwrap_or_else(|| json!([])) }))
    }

    pub async fn read_metadata(&self, token: &str, file_id: &str) -> Result<Value, ConnectorError> {
        let seg: String = url::form_urlencoded::byte_serialize(file_id.trim().as_bytes()).collect();
        let url = format!(
            "{}/files/{seg}?fields=id,name,mimeType,size,modifiedTime,webViewLink",
            self.http.base_url
        );
        self.http.get_json(&url, token, &[]).await
    }

    pub async fn upload_text_file(
        &self,
        token: &str,
        name: &str,
        content: &str,
        mime_type: Option<&str>,
    ) -> Result<Value, ConnectorError> {
        let upload_base = if self.http.base_url.contains("googleapis.com/drive/v3") {
            self.http
                .base_url
                .replace("googleapis.com/drive/v3", "googleapis.com/upload/drive/v3")
        } else {
            self.http.base_url.clone()
        };
        let url = format!("{upload_base}/files?uploadType=multipart");
        let effective_mime = mime_type.unwrap_or("text/plain");
        let res = self
            .http
            .post_multipart_related(
                &url,
                token,
                &json!({
                    "name": name.trim(),
                    "mimeType": effective_mime,
                }),
                effective_mime,
                content,
            )
            .await?;
        Ok(json!({
            "id": res.get("id").cloned().unwrap_or(Value::Null),
            "name": res.get("name").cloned().unwrap_or_else(|| json!(name)),
            "mime_type": effective_mime,
            "bytes_uploaded": content.len(),
        }))
    }
}
