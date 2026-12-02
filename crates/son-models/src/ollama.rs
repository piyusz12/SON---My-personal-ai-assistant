use futures_util::StreamExt;
use parking_lot::Mutex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::mpsc;

const RETRY_DELAYS_MS: &[u64] = &[500, 1000, 2000];
const HEALTH_CACHE_TTL_SECS: f64 = 30.0;

#[derive(Debug, Error)]
pub enum OllamaError {
    #[error("Ollama host unreachable: {0}")]
    Unreachable(String),

    #[error("Ollama returned error status {0}: {1}")]
    ApiError(u16, String),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaToolFunction {
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaToolCall {
    pub function: OllamaToolFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<OllamaToolCall>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_string(),
            content: content.into(),
            images: Vec::new(),
            tool_calls: Vec::new(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
            images: Vec::new(),
            tool_calls: Vec::new(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
            images: Vec::new(),
            tool_calls: Vec::new(),
        }
    }

    pub fn tool(content: impl Into<String>) -> Self {
        Self {
            role: "tool".to_string(),
            content: content.into(),
            images: Vec::new(),
            tool_calls: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<Value>,
    pub temperature: f32,
    pub num_ctx: usize,
    pub think: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatResponse {
    pub model: String,
    pub message: ChatMessage,
    pub ttft_ms: f64,
    pub total_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamChunk {
    pub token: String,
    pub done: bool,
    pub tool_calls: Vec<OllamaToolCall>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelMetadata {
    pub name: String,
    pub architecture: String,
    pub capabilities: Vec<String>,
    pub context_length: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RejectedModel {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisionProbeResult {
    pub selected_model: Option<String>,
    pub available_vision_models: Vec<ModelMetadata>,
    pub rejected_models: Vec<RejectedModel>,
}

/// Resilient async Ollama REST client with exponential backoff, TTFT measurement,
/// tool-calling, NDJSON streaming, vision inputs, and embedding generation.
pub struct OllamaClient {
    base_url: String,
    http: Client,
    health_cache: Mutex<Option<(Instant, bool)>>,
}

impl std::fmt::Debug for OllamaClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OllamaClient")
            .field("base_url", &self.base_url)
            .finish()
    }
}

impl OllamaClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        let clean = base_url.into().trim_end_matches('/').to_string();
        let http = Client::builder()
            .timeout(Duration::from_secs(120))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            base_url: clean,
            http,
            health_cache: Mutex::new(None),
        }
    }

    pub async fn is_healthy(&self) -> bool {
        {
            let guard = self.health_cache.lock();
            if let Some((ts, ok)) = *guard {
                if ts.elapsed().as_secs_f64() < HEALTH_CACHE_TTL_SECS {
                    return ok;
                }
            }
        }
        let ok = self
            .http
            .get(format!("{}/api/tags", self.base_url))
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success());
        *self.health_cache.lock() = Some((Instant::now(), ok));
        ok
    }

    pub async fn list_models(&self) -> Result<Vec<String>, OllamaError> {
        let resp = self
            .http
            .get(format!("{}/api/tags", self.base_url))
            .send()
            .await
            .map_err(|e| OllamaError::Unreachable(e.to_string()))?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let txt = resp.text().await.unwrap_or_default();
            return Err(OllamaError::ApiError(code, txt));
        }
        let body: Value = resp.json().await?;
        let names = body
            .get("models")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| {
                        m.get("name")
                            .and_then(|n| n.as_str())
                            .map(ToOwned::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(names)
    }

    pub async fn show_model(&self, model: &str) -> Result<ModelMetadata, OllamaError> {
        let resp = self
            .http
            .post(format!("{}/api/show", self.base_url))
            .json(&json!({ "model": model }))
            .send()
            .await
            .map_err(|e| OllamaError::Unreachable(e.to_string()))?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let txt = resp.text().await.unwrap_or_default();
            return Err(OllamaError::ApiError(code, txt));
        }
        let body: Value = resp.json().await?;
        let info = body.get("model_info");
        let architecture = info
            .and_then(|m| m.get("general.architecture"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let context_length = info
            .and_then(|m| m.as_object())
            .and_then(|obj| {
                obj.iter()
                    .find(|(k, _)| k.ends_with(".context_length"))
                    .and_then(|(_, v)| v.as_u64())
            })
            .unwrap_or(4096);
        let capabilities = body
            .get("capabilities")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Ok(ModelMetadata {
            name: model.to_string(),
            architecture,
            capabilities,
            context_length,
        })
    }

    /// Discover installed Ollama models capable of vision without pulling remote weights.
    pub async fn probe_vision_models(
        &self,
        preferred: &str,
    ) -> Result<VisionProbeResult, OllamaError> {
        let installed = self.list_models().await?;
        let mut candidates = Vec::new();
        let mut rejected = Vec::new();

        for name in installed {
            if let Ok(meta) = self.show_model(&name).await {
                if meta
                    .capabilities
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case("vision"))
                {
                    candidates.push(meta);
                }
            }
        }

        // Order preferred model first, then modern compatible architectures ahead of legacy mllama.
        candidates.sort_by(|a, b| {
            let a_pref = a.name.eq_ignore_ascii_case(preferred);
            let b_pref = b.name.eq_ignore_ascii_case(preferred);
            b_pref
                .cmp(&a_pref)
                .then_with(|| {
                    let a_mllama = a.architecture.eq_ignore_ascii_case("mllama");
                    let b_mllama = b.architecture.eq_ignore_ascii_case("mllama");
                    a_mllama.cmp(&b_mllama)
                })
                .then_with(|| a.name.cmp(&b.name))
        });

        let mut selected = None;
        for meta in &candidates {
            if meta.architecture.eq_ignore_ascii_case("mllama") {
                rejected.push(RejectedModel {
                    name: meta.name.clone(),
                    reason: "mllama architecture is unsupported by Ollama llama-server runner"
                        .to_string(),
                });
                continue;
            }
            if selected.is_none() {
                selected = Some(meta.name.clone());
            }
        }

        Ok(VisionProbeResult {
            selected_model: selected,
            available_vision_models: candidates,
            rejected_models: rejected,
        })
    }

    pub async fn embed(
        &self,
        model: &str,
        inputs: &[String],
    ) -> Result<Vec<Vec<f32>>, OllamaError> {
        let payload = json!({
            "model": model,
            "input": inputs,
        });
        let body = self.post_json_with_retry("/api/embed", &payload).await?;
        let arr = body
            .get("embeddings")
            .and_then(|v| v.as_array())
            .ok_or_else(|| OllamaError::ApiError(500, "Missing embeddings array".to_string()))?;
        let mut out = Vec::with_capacity(arr.len());
        for vec_val in arr {
            let floats: Vec<f32> = vec_val
                .as_array()
                .map(|elems| {
                    elems
                        .iter()
                        .filter_map(|n| n.as_f64().map(|f| f as f32))
                        .collect()
                })
                .unwrap_or_default();
            out.push(floats);
        }
        Ok(out)
    }

    pub async fn chat(&self, req: &ChatRequest) -> Result<ChatResponse, OllamaError> {
        let start = Instant::now();
        let mut payload = json!({
            "model": req.model,
            "messages": req.messages,
            "stream": false,
            "options": {
                "temperature": req.temperature,
                "num_ctx": req.num_ctx,
            }
        });
        if !req.tools.is_empty() {
            payload["tools"] = Value::Array(req.tools.clone());
        }
        if let Some(think) = req.think {
            payload["think"] = json!(think);
        }

        let body = self.post_json_with_retry("/api/chat", &payload).await?;
        let total_ms = start.elapsed().as_secs_f64() * 1000.0;
        let msg: ChatMessage = serde_json::from_value(
            body.get("message")
                .cloned()
                .unwrap_or_else(|| json!({"role": "assistant", "content": ""})),
        )
        .unwrap_or_else(|_| ChatMessage::assistant(""));

        Ok(ChatResponse {
            model: req.model.clone(),
            message: msg,
            ttft_ms: total_ms,
            total_ms,
        })
    }

    pub async fn chat_stream(
        &self,
        req: &ChatRequest,
        tx: mpsc::Sender<StreamChunk>,
    ) -> Result<ChatResponse, OllamaError> {
        let start = Instant::now();
        let mut ttft_ms: Option<f64> = None;
        let mut payload = json!({
            "model": req.model,
            "messages": req.messages,
            "stream": true,
            "options": {
                "temperature": req.temperature,
                "num_ctx": req.num_ctx,
            }
        });
        if !req.tools.is_empty() {
            payload["tools"] = Value::Array(req.tools.clone());
        }
        if let Some(think) = req.think {
            payload["think"] = json!(think);
        }

        let resp = self
            .http
            .post(format!("{}/api/chat", self.base_url))
            .json(&payload)
            .send()
            .await
            .map_err(|e| OllamaError::Unreachable(e.to_string()))?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let txt = resp.text().await.unwrap_or_default();
            return Err(OllamaError::ApiError(code, txt));
        }

        let mut stream = resp.bytes_stream();
        let mut buf = Vec::<u8>::new();
        let mut full_content = String::new();
        let mut tool_calls = Vec::new();

        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res?;
            buf.extend_from_slice(&chunk);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line_bytes);
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(obj) = serde_json::from_str::<Value>(trimmed) {
                    let msg_val = obj.get("message");
                    let token = msg_val
                        .and_then(|m| m.get("content"))
                        .and_then(|c| c.as_str())
                        .unwrap_or_default()
                        .to_string();
                    if !token.is_empty() && ttft_ms.is_none() {
                        ttft_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
                    }
                    full_content.push_str(&token);
                    if let Some(tc_val) = msg_val.and_then(|m| m.get("tool_calls")) {
                        if let Ok(parsed) =
                            serde_json::from_value::<Vec<OllamaToolCall>>(tc_val.clone())
                        {
                            tool_calls.extend(parsed);
                        }
                    }
                    let done = obj.get("done").and_then(|v| v.as_bool()).unwrap_or(false);
                    let _ = tx
                        .send(StreamChunk {
                            token,
                            done,
                            tool_calls: if done { tool_calls.clone() } else { Vec::new() },
                        })
                        .await;
                }
            }
        }

        let total_ms = start.elapsed().as_secs_f64() * 1000.0;
        Ok(ChatResponse {
            model: req.model.clone(),
            message: ChatMessage {
                role: "assistant".to_string(),
                content: full_content,
                images: Vec::new(),
                tool_calls,
            },
            ttft_ms: ttft_ms.unwrap_or(total_ms),
            total_ms,
        })
    }

    async fn post_json_with_retry(
        &self,
        path: &str,
        payload: &Value,
    ) -> Result<Value, OllamaError> {
        let mut last_err = OllamaError::Unreachable("No attempts run".to_string());
        for (attempt, delay_ms) in std::iter::once(&0u64)
            .chain(RETRY_DELAYS_MS.iter())
            .enumerate()
        {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(*delay_ms)).await;
            }
            match self
                .http
                .post(format!("{}{path}", self.base_url))
                .json(payload)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    return Ok(resp.json().await?);
                }
                Ok(resp) => {
                    let code = resp.status().as_u16();
                    let txt = resp.text().await.unwrap_or_default();
                    let non_retryable = code < 500
                        || txt.contains("unknown model architecture")
                        || txt.contains("out of memory")
                        || txt.contains("not found");
                    last_err = OllamaError::ApiError(code, txt);
                    if non_retryable {
                        return Err(last_err);
                    }
                }
                Err(e) => {
                    last_err = OllamaError::Unreachable(e.to_string());
                }
            }
        }
        Err(last_err)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn constructs_requests_and_probes_local_ollama_gracefully() {
        let client = OllamaClient::new("http://127.0.0.1:11434");
        let healthy = client.is_healthy().await;
        if healthy {
            let models = client.list_models().await.unwrap();
            assert!(!models.is_empty());
        }
    }
}
