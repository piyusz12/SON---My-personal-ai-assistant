//! Concrete local and cloud `AIProvider` adapters for Ollama, OpenAI-compatible,
//! Anthropic, and Gemini inference APIs (`Phase 3` & `Phase 4`).
//!
//! Security & honesty invariants:
//! - Secrets (API keys) live only in memory from `DpapiSecretVault` and are sent strictly in HTTP
//!   headers (`Authorization`, `x-api-key`, `x-goog-api-key`)—never in URLs, logs, or JSON configs.
//! - Missing token usage stays `usage_available = false`; missing pricing stays `None`.

use crate::provider::{BoxProviderFuture, ProviderError};
use crate::sse::{SseEvent, SseParser};
use crate::types::{
    ModelCapabilities, ProviderConfig, ProviderHealthReport, ProviderKind, ProviderModelInfo,
    StreamDelta, StreamEvent, TaskRole, TokenUsage, UnifiedChatMessage, UnifiedChatRequest,
    UnifiedChatResponse, UnifiedToolCall,
};
use crate::usage::reference_model_pricing;
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use son_models::{ChatMessage as OllamaMsg, ChatRequest as OllamaReq, OllamaClient};
use son_telemetry::scrub_sensitive_text;
use son_windows::DpapiSecretVault;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use url::Url;

pub fn secret_key_for_provider(provider_id: &str) -> String {
    format!("provider:{provider_id}:api_key")
}

/// Constructs an `AIProvider` adapter from non-secret config + optional DPAPI vault lookup.
pub fn build_adapter(
    cfg: &ProviderConfig,
    vault: Option<&DpapiSecretVault>,
) -> Result<Arc<dyn crate::AIProvider>, ProviderError> {
    if !cfg.enabled {
        return Err(ProviderError::Unavailable(cfg.provider_id.clone()));
    }
    let base_url = cfg
        .base_url
        .clone()
        .or_else(|| cfg.kind.default_base_url().map(str::to_string))
        .ok_or_else(|| {
            ProviderError::Unavailable(format!("{} (missing base_url)", cfg.provider_id))
        })?;
    validate_base_url(&cfg.provider_id, &base_url, !cfg.kind.is_inherently_local())?;

    let secret_name = secret_key_for_provider(&cfg.provider_id);
    let api_key = vault
        .and_then(|v| v.get_secret(&secret_name).ok().flatten())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if !cfg.kind.is_inherently_local() && api_key.is_none() {
        return Err(ProviderError::InvalidCredentials {
            provider: cfg.provider_id.clone(),
            reason: "No API key stored in Windows DPAPI vault for this cloud provider.".to_string(),
        });
    }

    let timeout = Duration::from_secs(cfg.timeout_secs.clamp(5, 600));
    // Never follow HTTP redirects automatically so credentials/SSRF cannot pivot targets.
    let http = Client::builder()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| ProviderError::Network {
            provider: cfg.provider_id.clone(),
            message: scrub_sensitive_text(&e.to_string()),
        })?;

    let adapter: Arc<dyn crate::AIProvider> = match cfg.kind {
        ProviderKind::Ollama => Arc::new(OllamaProviderAdapter::new(
            cfg.provider_id.clone(),
            base_url,
            cfg.default_model.clone(),
        )),
        ProviderKind::OpenAiCompatibleLocal
        | ProviderKind::OpenAi
        | ProviderKind::GenericOpenAiCompatible => Arc::new(OpenAiCompatibleAdapter {
            provider_id: cfg.provider_id.clone(),
            kind: cfg.kind,
            base_url: base_url.trim_end_matches('/').to_string(),
            default_model: cfg.default_model.clone(),
            api_key,
            http,
        }),
        ProviderKind::Anthropic => Arc::new(AnthropicAdapter {
            provider_id: cfg.provider_id.clone(),
            base_url: base_url.trim_end_matches('/').to_string(),
            default_model: cfg.default_model.clone(),
            api_key: api_key.unwrap_or_default(),
            http,
        }),
        ProviderKind::Gemini => Arc::new(GeminiAdapter {
            provider_id: cfg.provider_id.clone(),
            base_url: base_url.trim_end_matches('/').to_string(),
            default_model: cfg.default_model.clone(),
            api_key: api_key.unwrap_or_default(),
            http,
        }),
    };
    Ok(adapter)
}

fn validate_base_url(
    provider_id: &str,
    raw: &str,
    require_https_remote: bool,
) -> Result<(), ProviderError> {
    let parsed = Url::parse(raw).map_err(|e| ProviderError::Network {
        provider: provider_id.to_string(),
        message: format!("Invalid provider base_url: {e}"),
    })?;
    match parsed.scheme() {
        "https" => Ok(()),
        "http" if !require_https_remote || is_url_local_host(raw) => Ok(()),
        "http" => Err(ProviderError::Network {
            provider: provider_id.to_string(),
            message: "Remote cloud provider base_url must use https:// (plaintext http is permitted only for loopback hosts)".to_string(),
        }),
        other => Err(ProviderError::Network {
            provider: provider_id.to_string(),
            message: format!("Unsupported URL scheme '{other}' (expected http or https)"),
        }),
    }
}

fn is_url_local_host(base_url: &str) -> bool {
    let Ok(parsed) = Url::parse(base_url) else {
        return false;
    };
    matches!(
        parsed.host_str().map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    )
}

fn map_reqwest_err(provider_id: &str, err: reqwest::Error) -> ProviderError {
    if err.is_timeout() {
        ProviderError::Timeout(provider_id.to_string())
    } else {
        ProviderError::Network {
            provider: provider_id.to_string(),
            message: scrub_sensitive_text(&err.to_string()),
        }
    }
}

fn map_status_error(provider_id: &str, status: u16, body: &str) -> ProviderError {
    let clean = scrub_sensitive_text(body);
    let truncated: String = clean.chars().take(400).collect();
    if status == 401 || status == 403 {
        ProviderError::InvalidCredentials {
            provider: provider_id.to_string(),
            reason: format!("HTTP {status}: {truncated}"),
        }
    } else if status == 429 {
        ProviderError::RateLimited {
            provider: provider_id.to_string(),
            reason: truncated,
        }
    } else {
        ProviderError::ApiError {
            provider: provider_id.to_string(),
            status,
            message: truncated,
        }
    }
}

fn extract_json_object(raw: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(raw.trim()) {
        return Some(v);
    }
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    if end > start {
        serde_json::from_str::<Value>(&raw[start..=end]).ok()
    } else {
        None
    }
}

async fn check_cancelled<T>(
    provider_id: &str,
    cancel: &CancellationToken,
    fut: impl std::future::Future<Output = Result<T, ProviderError>>,
) -> Result<T, ProviderError> {
    if cancel.is_cancelled() {
        return Err(ProviderError::Cancelled(provider_id.to_string()));
    }
    tokio::select! {
        _ = cancel.cancelled() => Err(ProviderError::Cancelled(provider_id.to_string())),
        res = fut => res,
    }
}

fn attach_pricing(mut info: ProviderModelInfo, kind: ProviderKind) -> ProviderModelInfo {
    if let Some((in_p, out_p, updated)) = reference_model_pricing(kind, &info.id) {
        info.pricing_per_1m_input_usd = Some(in_p);
        info.pricing_per_1m_output_usd = Some(out_p);
        info.pricing_updated_at = Some(updated.to_string());
    }
    info
}

async fn emit_stream_event(tx: &mpsc::Sender<StreamEvent>, event: StreamEvent) {
    let _ = tx.send(event).await;
}

/// Shared chunked SSE byte-stream reader pushing parsed `StreamEvent`s immediately per chunk.
async fn drive_sse_stream<F>(
    provider_id: &str,
    resp: reqwest::Response,
    tx: &mpsc::Sender<StreamEvent>,
    cancel: &CancellationToken,
    mut on_event: F,
) -> Result<(), ProviderError>
where
    F: FnMut(SseEvent, &mut Vec<StreamEvent>) -> Result<bool, ProviderError>,
{
    let mut stream = resp.bytes_stream();
    let mut parser = SseParser::new();
    let mut pending = Vec::new();

    loop {
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled(provider_id.to_string()));
        }
        let next_chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                return Err(ProviderError::Cancelled(provider_id.to_string()));
            }
            item = stream.next() => item,
        };

        let Some(chunk_res) = next_chunk else {
            break;
        };
        let bytes = chunk_res.map_err(|e| ProviderError::Network {
            provider: provider_id.to_string(),
            message: format!("Stream read interrupted: {e}"),
        })?;
        for ev in parser.feed_bytes(&bytes)? {
            let stop = match on_event(ev, &mut pending) {
                Ok(s) => s,
                Err(err) => {
                    for se in pending.drain(..) {
                        emit_stream_event(tx, se).await;
                    }
                    return Err(err);
                }
            };
            for se in pending.drain(..) {
                emit_stream_event(tx, se).await;
            }
            if stop {
                return Ok(());
            }
        }
    }

    for ev in parser.finish()? {
        let stop = match on_event(ev, &mut pending) {
            Ok(s) => s,
            Err(err) => {
                for se in pending.drain(..) {
                    emit_stream_event(tx, se).await;
                }
                return Err(err);
            }
        };
        for se in pending.drain(..) {
            emit_stream_event(tx, se).await;
        }
        if stop {
            return Ok(());
        }
    }
    Ok(())
}

/// Bridges `stream_events` onto legacy `AIProvider::stream` `(UnifiedChatResponse, Vec<StreamDelta>)` callers.
async fn collect_stream_deltas(
    adapter: &dyn crate::AIProvider,
    req: &UnifiedChatRequest,
    cancel: &CancellationToken,
) -> Result<(UnifiedChatResponse, Vec<StreamDelta>), ProviderError> {
    let (tx, mut rx) = mpsc::channel::<StreamEvent>(128);
    let collector = tokio::spawn(async move {
        let mut deltas = Vec::new();
        while let Some(ev) = rx.recv().await {
            match ev {
                StreamEvent::TextDelta { text } => {
                    deltas.push(StreamDelta { text, done: false });
                }
                StreamEvent::Done { .. } => {
                    deltas.push(StreamDelta {
                        text: String::new(),
                        done: true,
                    });
                }
                _ => {}
            }
        }
        deltas
    });
    let res = adapter.stream_events(req, tx, cancel).await;
    let deltas = collector.await.unwrap_or_default();
    res.map(|resp| (resp, deltas))
}

// ---------------------------------------------------------------------------
// Ollama Provider Adapter (wraps existing son-models OllamaClient)
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct OllamaProviderAdapter {
    provider_id: String,
    base_url: String,
    default_model: String,
    client: OllamaClient,
}

impl OllamaProviderAdapter {
    pub fn new(provider_id: String, base_url: String, default_model: String) -> Self {
        let client = OllamaClient::new(base_url.clone());
        Self {
            provider_id,
            base_url,
            default_model,
            client,
        }
    }

    fn map_messages(messages: &[UnifiedChatMessage]) -> Vec<OllamaMsg> {
        messages
            .iter()
            .map(|m| OllamaMsg {
                role: m.role.clone(),
                content: m.content.clone(),
                images: m.images_base64.clone(),
                tool_calls: Vec::new(),
            })
            .collect()
    }

    fn effective_model<'a>(&'a self, req: &'a UnifiedChatRequest) -> &'a str {
        if req.model.trim().is_empty() {
            &self.default_model
        } else {
            &req.model
        }
    }

    fn build_ollama_req(req: &UnifiedChatRequest, model: String) -> OllamaReq {
        let default_temp = match req.task_role {
            TaskRole::Coding | TaskRole::Planning | TaskRole::Vision => 0.2,
            _ => 0.7,
        };
        OllamaReq {
            model,
            messages: Self::map_messages(&req.messages),
            tools: req.tools.clone(),
            temperature: req.temperature.unwrap_or(default_temp),
            num_ctx: 4096,
            // Explicitly disable hidden thinking for local Qwen3/Qwen3.5/MiMo chat & tool calls so
            // tokens stream directly to `message.content` without stalling or exhausting token caps.
            think: Some(false),
        }
    }
}

impl crate::AIProvider for OllamaProviderAdapter {
    fn provider_id(&self) -> &str {
        &self.provider_id
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::Ollama
    }

    fn is_local(&self) -> bool {
        true
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            supports_chat: true,
            supports_tools: true,
            supports_structured_json: true,
            supports_streaming: true,
            supports_vision: true,
            supports_embeddings: true,
            supports_audio: false,
            context_window: Some(4096),
        }
    }

    fn list_models<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Vec<ProviderModelInfo>> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async {
            let names = self
                .client
                .list_models()
                .await
                .map_err(|e| ProviderError::Network {
                    provider: self.provider_id.clone(),
                    message: e.to_string(),
                })?;
            Ok(names
                .into_iter()
                .map(|id| {
                    attach_pricing(
                        ProviderModelInfo {
                            display_name: id.clone(),
                            id,
                            provider_id: self.provider_id.clone(),
                            capabilities: self.capabilities(),
                            pricing_per_1m_input_usd: None,
                            pricing_per_1m_output_usd: None,
                            pricing_updated_at: None,
                        },
                        ProviderKind::Ollama,
                    )
                })
                .collect())
        }))
    }

    fn get_model_info<'a>(
        &'a self,
        model_id: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, ProviderModelInfo> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async {
            let meta =
                self.client
                    .show_model(model_id)
                    .await
                    .map_err(|e| ProviderError::Network {
                        provider: self.provider_id.clone(),
                        message: e.to_string(),
                    })?;
            let caps = ModelCapabilities {
                supports_chat: true,
                supports_tools: meta.capabilities.iter().any(|c| c == "tools"),
                supports_structured_json: true,
                supports_streaming: true,
                supports_vision: meta.capabilities.iter().any(|c| c == "vision"),
                supports_embeddings: meta.capabilities.iter().any(|c| c == "embedding"),
                supports_audio: false,
                context_window: u32::try_from(meta.context_length).ok(),
            };
            Ok(attach_pricing(
                ProviderModelInfo {
                    id: meta.name.clone(),
                    display_name: meta.name,
                    provider_id: self.provider_id.clone(),
                    capabilities: caps,
                    pricing_per_1m_input_usd: None,
                    pricing_per_1m_output_usd: None,
                    pricing_updated_at: None,
                },
                ProviderKind::Ollama,
            ))
        }))
    }

    fn generate<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async {
            let model = self.effective_model(req).to_string();
            let oreq = Self::build_ollama_req(req, model);
            let resp = self
                .client
                .chat(&oreq)
                .await
                .map_err(|e| ProviderError::Network {
                    provider: self.provider_id.clone(),
                    message: e.to_string(),
                })?;
            let calls = resp
                .message
                .tool_calls
                .into_iter()
                .enumerate()
                .map(|(i, tc)| UnifiedToolCall {
                    id: format!("ollama_call_{i}"),
                    name: tc.function.name,
                    arguments: tc.function.arguments,
                })
                .collect();
            Ok(UnifiedChatResponse {
                provider_id: self.provider_id.clone(),
                provider_kind: ProviderKind::Ollama,
                model: resp.model,
                is_local: true,
                fallback_used: false,
                content: resp.message.content,
                tool_calls: calls,
                usage: TokenUsage::default(),
                estimated_cost_usd: Some(0.0),
                pricing_updated_at: None,
                duration_ms: resp.total_ms,
                privacy_preview: None,
            })
        }))
    }

    fn stream<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, (UnifiedChatResponse, Vec<StreamDelta>)> {
        Box::pin(collect_stream_deltas(self, req, cancel))
    }

    fn stream_events<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        tx: mpsc::Sender<StreamEvent>,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async move {
            let model = self.effective_model(req).to_string();
            emit_stream_event(
                &tx,
                StreamEvent::Start {
                    provider_id: self.provider_id.clone(),
                    model: model.clone(),
                },
            )
            .await;

            let oreq = Self::build_ollama_req(req, model);
            let (chunk_tx, mut chunk_rx) = mpsc::channel::<son_models::StreamChunk>(64);
            let fwd_tx = tx.clone();
            let fwd = tokio::spawn(async move {
                let mut seen_done = false;
                while let Some(c) = chunk_rx.recv().await {
                    if !c.token.is_empty() {
                        let _ = fwd_tx.send(StreamEvent::TextDelta { text: c.token }).await;
                    }
                    if c.done && !seen_done {
                        seen_done = true;
                        for (idx, tc) in c.tool_calls.iter().enumerate() {
                            let id = format!("ollama_call_{idx}");
                            let _ = fwd_tx
                                .send(StreamEvent::ToolCallStart {
                                    index: idx,
                                    id: id.clone(),
                                    name: tc.function.name.clone(),
                                })
                                .await;
                            let _ = fwd_tx
                                .send(StreamEvent::ToolCallComplete {
                                    index: idx,
                                    id,
                                    name: tc.function.name.clone(),
                                    arguments: tc.function.arguments.clone(),
                                })
                                .await;
                        }
                    }
                }
            });

            let resp = self
                .client
                .chat_stream(&oreq, chunk_tx)
                .await
                .map_err(|e| ProviderError::Network {
                    provider: self.provider_id.clone(),
                    message: e.to_string(),
                })?;
            let _ = fwd.await;

            let calls: Vec<UnifiedToolCall> = resp
                .message
                .tool_calls
                .iter()
                .enumerate()
                .map(|(idx, c)| UnifiedToolCall {
                    id: format!("ollama_call_{idx}"),
                    name: c.function.name.clone(),
                    arguments: c.function.arguments.clone(),
                })
                .collect();

            emit_stream_event(
                &tx,
                StreamEvent::FinishReason {
                    reason: if calls.is_empty() {
                        "stop".to_string()
                    } else {
                        "tool_calls".to_string()
                    },
                },
            )
            .await;
            emit_stream_event(
                &tx,
                StreamEvent::Done {
                    full_text: resp.message.content.clone(),
                    duration_ms: resp.total_ms,
                },
            )
            .await;

            Ok(UnifiedChatResponse {
                provider_id: self.provider_id.clone(),
                provider_kind: ProviderKind::Ollama,
                model: resp.model,
                is_local: true,
                fallback_used: false,
                content: resp.message.content,
                tool_calls: calls,
                usage: TokenUsage::default(),
                estimated_cost_usd: Some(0.0),
                pricing_updated_at: None,
                duration_ms: resp.total_ms,
                privacy_preview: None,
            })
        }))
    }

    fn generate_structured<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        schema: &'a Value,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Value> {
        Box::pin(async move {
            let mut augmented = req.clone();
            augmented.messages.push(UnifiedChatMessage {
                role: "system".to_string(),
                content: format!(
                    "Respond ONLY with valid JSON matching this schema: {}",
                    schema
                ),
                images_base64: Vec::new(),
                tool_call_id: None,
                tool_calls: Vec::new(),
            });
            let resp = self.generate(&augmented, cancel).await?;
            extract_json_object(&resp.content).ok_or_else(|| ProviderError::ApiError {
                provider: self.provider_id.clone(),
                status: 422,
                message: "Model did not return valid JSON for structured request.".to_string(),
            })
        })
    }

    fn run_tool_exchange<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        self.generate(req, cancel)
    }

    fn embed<'a>(
        &'a self,
        model: &'a str,
        input: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Vec<f32>> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async move {
            let m = if model.trim().is_empty() {
                "nomic-embed-text:latest"
            } else {
                model
            };
            let mut vecs = self
                .client
                .embed(m, &[input.to_string()])
                .await
                .map_err(|e| ProviderError::Network {
                    provider: self.provider_id.clone(),
                    message: e.to_string(),
                })?;
            vecs.pop().ok_or_else(|| ProviderError::ApiError {
                provider: self.provider_id.clone(),
                status: 500,
                message: "Ollama returned empty embedding vector list.".to_string(),
            })
        }))
    }

    fn check_health<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, ProviderHealthReport> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async {
            let start = Instant::now();
            let healthy = self.client.is_healthy().await;
            let models = if healthy {
                self.client.list_models().await.unwrap_or_default().len()
            } else {
                0
            };
            Ok(ProviderHealthReport {
                provider_id: self.provider_id.clone(),
                kind: ProviderKind::Ollama,
                is_local: true,
                healthy,
                reachable: healthy,
                credentials_present: true,
                models_discovered: models,
                latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                message: if healthy {
                    format!(
                        "Connected to Ollama at {} ({models} models).",
                        self.base_url
                    )
                } else {
                    format!("Ollama not reachable at {}.", self.base_url)
                },
            })
        }))
    }
}

// ---------------------------------------------------------------------------
// OpenAI / OpenAI-Compatible (Local LM Studio / vLLM or Cloud OpenAI / Custom)
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct OpenAiCompatibleAdapter {
    provider_id: String,
    kind: ProviderKind,
    base_url: String,
    default_model: String,
    api_key: Option<String>,
    http: Client,
}

impl OpenAiCompatibleAdapter {
    fn is_local_endpoint(&self) -> bool {
        self.kind == ProviderKind::OpenAiCompatibleLocal
            || (self.kind == ProviderKind::GenericOpenAiCompatible
                && is_url_local_host(&self.base_url))
    }

    fn map_messages(messages: &[UnifiedChatMessage]) -> Vec<Value> {
        messages
            .iter()
            .map(|m| {
                if !m.images_base64.is_empty() && m.role == "user" {
                    let mut parts = vec![json!({ "type": "text", "text": m.content })];
                    for b64 in &m.images_base64 {
                        parts.push(json!({
                            "type": "image_url",
                            "image_url": { "url": format!("data:image/png;base64,{b64}") }
                        }));
                    }
                    json!({ "role": "user", "content": parts })
                } else if m.role == "tool" {
                    json!({
                        "role": "tool",
                        "tool_call_id": m.tool_call_id.clone().unwrap_or_else(|| "call_0".to_string()),
                        "content": m.content
                    })
                } else if !m.tool_calls.is_empty() {
                    let calls: Vec<Value> = m
                        .tool_calls
                        .iter()
                        .map(|c| {
                            json!({
                                "id": c.id,
                                "type": "function",
                                "function": {
                                    "name": c.name,
                                    "arguments": c.arguments.to_string()
                                }
                            })
                        })
                        .collect();
                    json!({ "role": m.role, "content": m.content, "tool_calls": calls })
                } else {
                    json!({ "role": m.role, "content": m.content })
                }
            })
            .collect()
    }

    fn parse_response(
        &self,
        model_req: &str,
        body: Value,
        duration_ms: f64,
    ) -> UnifiedChatResponse {
        let model = body
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or(model_req)
            .to_string();
        let choice = body
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first());
        let msg = choice.and_then(|c| c.get("message"));
        let content = msg
            .and_then(|m| m.get("content"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let tool_calls = msg
            .and_then(|m| m.get("tool_calls"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .enumerate()
                    .map(|(i, tc)| {
                        let name = tc
                            .pointer("/function/name")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string();
                        let raw_args = tc
                            .pointer("/function/arguments")
                            .cloned()
                            .unwrap_or_else(|| json!({}));
                        let arguments = if let Some(s) = raw_args.as_str() {
                            serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({ "raw": s }))
                        } else {
                            raw_args
                        };
                        UnifiedToolCall {
                            id: tc
                                .get("id")
                                .and_then(|v| v.as_str())
                                .map(str::to_string)
                                .unwrap_or_else(|| format!("openai_call_{i}")),
                            name,
                            arguments,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let usage_obj = body.get("usage");
        let in_t = usage_obj
            .and_then(|u| u.get("prompt_tokens"))
            .and_then(|v| v.as_u64());
        let out_t = usage_obj
            .and_then(|u| u.get("completion_tokens"))
            .and_then(|v| v.as_u64());
        let cached_t = usage_obj
            .and_then(|u| u.pointer("/prompt_tokens_details/cached_tokens"))
            .and_then(|v| v.as_u64());
        let usage = TokenUsage {
            usage_available: in_t.is_some() || out_t.is_some(),
            input_tokens: in_t,
            output_tokens: out_t,
            cached_tokens: cached_t,
        };

        UnifiedChatResponse {
            provider_id: self.provider_id.clone(),
            provider_kind: self.kind,
            model,
            is_local: self.is_local_endpoint(),
            fallback_used: false,
            content,
            tool_calls,
            usage,
            estimated_cost_usd: None,
            pricing_updated_at: None,
            duration_ms,
            privacy_preview: None,
        }
    }
}

impl crate::AIProvider for OpenAiCompatibleAdapter {
    fn provider_id(&self) -> &str {
        &self.provider_id
    }

    fn kind(&self) -> ProviderKind {
        self.kind
    }

    fn is_local(&self) -> bool {
        self.is_local_endpoint()
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            supports_chat: true,
            supports_tools: true,
            supports_structured_json: true,
            supports_streaming: true,
            supports_vision: true,
            supports_embeddings: true,
            supports_audio: false,
            context_window: Some(128_000),
        }
    }

    fn list_models<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Vec<ProviderModelInfo>> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async {
            let mut req = self.http.get(format!("{}/models", self.base_url));
            if let Some(key) = &self.api_key {
                req = req.bearer_auth(key);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            if status >= 400 {
                return Err(map_status_error(&self.provider_id, status, &text));
            }
            let val: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({}));
            let list = val
                .get("data")
                .and_then(|d| d.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| item.get("id").and_then(|s| s.as_str()))
                        .map(|id| {
                            attach_pricing(
                                ProviderModelInfo {
                                    id: id.to_string(),
                                    display_name: id.to_string(),
                                    provider_id: self.provider_id.clone(),
                                    capabilities: self.capabilities(),
                                    pricing_per_1m_input_usd: None,
                                    pricing_per_1m_output_usd: None,
                                    pricing_updated_at: None,
                                },
                                self.kind,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(list)
        }))
    }

    fn get_model_info<'a>(
        &'a self,
        model_id: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, ProviderModelInfo> {
        Box::pin(async move {
            let models = self.list_models(cancel).await?;
            Ok(models
                .into_iter()
                .find(|m| m.id == model_id)
                .unwrap_or_else(|| {
                    attach_pricing(
                        ProviderModelInfo {
                            id: model_id.to_string(),
                            display_name: model_id.to_string(),
                            provider_id: self.provider_id.clone(),
                            capabilities: self.capabilities(),
                            pricing_per_1m_input_usd: None,
                            pricing_per_1m_output_usd: None,
                            pricing_updated_at: None,
                        },
                        self.kind,
                    )
                }))
        })
    }

    fn generate<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async {
            let start = Instant::now();
            let model = if req.model.trim().is_empty() {
                self.default_model.clone()
            } else {
                req.model.clone()
            };
            let mut payload = json!({
                "model": model,
                "messages": Self::map_messages(&req.messages),
            });
            if let Some(t) = req.temperature {
                payload["temperature"] = json!(t);
            }
            if let Some(m) = req.max_tokens {
                payload["max_tokens"] = json!(m);
            }
            if !req.tools.is_empty() {
                payload["tools"] = Value::Array(req.tools.clone());
            }
            if let Some(schema) = &req.structured_schema {
                payload["response_format"] = json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": "son_structured_response",
                        "schema": schema
                    }
                });
            }

            let mut http_req = self
                .http
                .post(format!("{}/chat/completions", self.base_url))
                .json(&payload);
            if let Some(key) = &self.api_key {
                http_req = http_req.bearer_auth(key);
            }
            let resp = http_req
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            if status >= 400 {
                return Err(map_status_error(&self.provider_id, status, &text));
            }
            let body: Value = serde_json::from_str(&text).map_err(|e| ProviderError::ApiError {
                provider: self.provider_id.clone(),
                status,
                message: format!("Malformed JSON response from OpenAI-compatible endpoint: {e}"),
            })?;
            Ok(self.parse_response(&model, body, start.elapsed().as_secs_f64() * 1000.0))
        }))
    }

    fn stream<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, (UnifiedChatResponse, Vec<StreamDelta>)> {
        Box::pin(collect_stream_deltas(self, req, cancel))
    }

    fn stream_events<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        tx: mpsc::Sender<StreamEvent>,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async move {
            let start = Instant::now();
            let model = if req.model.trim().is_empty() {
                self.default_model.clone()
            } else {
                req.model.clone()
            };
            let mut payload = json!({
                "model": model,
                "messages": Self::map_messages(&req.messages),
                "stream": true,
                "stream_options": { "include_usage": true },
            });
            if let Some(t) = req.temperature {
                payload["temperature"] = json!(t);
            }
            if let Some(m) = req.max_tokens {
                payload["max_tokens"] = json!(m);
            }
            if !req.tools.is_empty() {
                payload["tools"] = Value::Array(req.tools.clone());
            }
            if let Some(schema) = &req.structured_schema {
                payload["response_format"] = json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": "son_structured_response",
                        "schema": schema
                    }
                });
            }

            let mut http_req = self
                .http
                .post(format!("{}/chat/completions", self.base_url))
                .json(&payload);
            if let Some(key) = &self.api_key {
                http_req = http_req.bearer_auth(key);
            }
            let mut resp = http_req
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            if resp.status().as_u16() == 400 {
                let err_txt = resp.text().await.unwrap_or_default();
                if err_txt.contains("stream_options") {
                    if let Some(obj) = payload.as_object_mut() {
                        obj.remove("stream_options");
                    }
                    let mut retry_req = self
                        .http
                        .post(format!("{}/chat/completions", self.base_url))
                        .json(&payload);
                    if let Some(key) = &self.api_key {
                        retry_req = retry_req.bearer_auth(key);
                    }
                    resp = retry_req
                        .send()
                        .await
                        .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
                } else {
                    return Err(map_status_error(&self.provider_id, 400, &err_txt));
                }
            }
            let status = resp.status().as_u16();
            if status >= 400 {
                let text = resp.text().await.unwrap_or_default();
                return Err(map_status_error(&self.provider_id, status, &text));
            }

            emit_stream_event(
                &tx,
                StreamEvent::Start {
                    provider_id: self.provider_id.clone(),
                    model: model.clone(),
                },
            )
            .await;

            let mut full_content = String::new();
            let mut final_model = model.clone();
            let mut usage = TokenUsage::default();
            let mut tool_acc: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
            let mut started_tools: BTreeSet<usize> = BTreeSet::new();

            drive_sse_stream(&self.provider_id, resp, &tx, cancel, |sse, out_events| {
                let trimmed = sse.data.trim();
                if trimmed.is_empty() {
                    return Ok(false);
                }
                if trimmed == "[DONE]" {
                    return Ok(true);
                }
                let val: Value = serde_json::from_str(trimmed).map_err(|e| {
                    let msg = format!("Malformed JSON in OpenAI SSE stream: {e}");
                    out_events.push(StreamEvent::Error {
                        message: msg.clone(),
                        retryable: false,
                    });
                    ProviderError::ApiError {
                        provider: self.provider_id.clone(),
                        status: 502,
                        message: msg,
                    }
                })?;

                if let Some(err_obj) = val.get("error") {
                    let msg = err_obj
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Streaming API error")
                        .to_string();
                    out_events.push(StreamEvent::Error {
                        message: msg.clone(),
                        retryable: false,
                    });
                    return Err(ProviderError::ApiError {
                        provider: self.provider_id.clone(),
                        status: 502,
                        message: msg,
                    });
                }

                if let Some(m) = val.get("model").and_then(|v| v.as_str()) {
                    if !m.trim().is_empty() {
                        final_model = m.to_string();
                    }
                }

                if let Some(usage_obj) = val.get("usage").filter(|v| !v.is_null()) {
                    let in_t = usage_obj.get("prompt_tokens").and_then(|v| v.as_u64());
                    let out_t = usage_obj.get("completion_tokens").and_then(|v| v.as_u64());
                    let cached_t = usage_obj
                        .pointer("/prompt_tokens_details/cached_tokens")
                        .and_then(|v| v.as_u64());
                    usage = TokenUsage {
                        usage_available: in_t.is_some() || out_t.is_some(),
                        input_tokens: in_t,
                        output_tokens: out_t,
                        cached_tokens: cached_t,
                    };
                    out_events.push(StreamEvent::Usage {
                        usage: usage.clone(),
                    });
                }

                if let Some(choice) = val.pointer("/choices/0") {
                    if let Some(delta) = choice.get("delta") {
                        if let Some(text) = delta.get("content").and_then(|v| v.as_str()) {
                            if !text.is_empty() {
                                full_content.push_str(text);
                                out_events.push(StreamEvent::TextDelta {
                                    text: text.to_string(),
                                });
                            }
                        }
                        if let Some(tcs) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                            for tc in tcs {
                                let idx =
                                    tc.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                let entry = tool_acc.entry(idx).or_insert_with(|| {
                                    (format!("call_{idx}"), String::new(), String::new())
                                });
                                if let Some(id) = tc.get("id").and_then(|v| v.as_str()) {
                                    if !id.is_empty() {
                                        entry.0 = id.to_string();
                                    }
                                }
                                if let Some(fn_obj) = tc.get("function") {
                                    if let Some(name) = fn_obj.get("name").and_then(|v| v.as_str())
                                    {
                                        if !name.is_empty() {
                                            entry.1.push_str(name);
                                        }
                                    }
                                    if !started_tools.contains(&idx) && !entry.1.is_empty() {
                                        started_tools.insert(idx);
                                        out_events.push(StreamEvent::ToolCallStart {
                                            index: idx,
                                            id: entry.0.clone(),
                                            name: entry.1.clone(),
                                        });
                                    }
                                    if let Some(args_delta) =
                                        fn_obj.get("arguments").and_then(|v| v.as_str())
                                    {
                                        if !args_delta.is_empty() {
                                            entry.2.push_str(args_delta);
                                            out_events.push(StreamEvent::ToolCallDelta {
                                                index: idx,
                                                id: entry.0.clone(),
                                                arguments_delta: args_delta.to_string(),
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(fr) = choice.get("finish_reason").and_then(|v| v.as_str()) {
                        if !fr.is_empty() {
                            out_events.push(StreamEvent::FinishReason {
                                reason: fr.to_string(),
                            });
                        }
                    }
                }
                Ok(false)
            })
            .await?;

            let mut tool_calls = Vec::new();
            for (idx, (id, name, args_str)) in tool_acc {
                let args = if args_str.trim().is_empty() {
                    json!({})
                } else {
                    serde_json::from_str::<Value>(&args_str).map_err(|e| {
                        ProviderError::ApiError {
                            provider: self.provider_id.clone(),
                            status: 502,
                            message: format!(
                                "Malformed JSON arguments in streamed tool call '{name}': {e}"
                            ),
                        }
                    })?
                };
                emit_stream_event(
                    &tx,
                    StreamEvent::ToolCallComplete {
                        index: idx,
                        id: id.clone(),
                        name: name.clone(),
                        arguments: args.clone(),
                    },
                )
                .await;
                tool_calls.push(UnifiedToolCall {
                    id,
                    name,
                    arguments: args,
                });
            }

            let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
            emit_stream_event(
                &tx,
                StreamEvent::Done {
                    full_text: full_content.clone(),
                    duration_ms,
                },
            )
            .await;

            Ok(UnifiedChatResponse {
                provider_id: self.provider_id.clone(),
                provider_kind: self.kind,
                model: final_model,
                is_local: self.is_local_endpoint(),
                fallback_used: false,
                content: full_content,
                tool_calls,
                usage,
                estimated_cost_usd: None,
                pricing_updated_at: None,
                duration_ms,
                privacy_preview: None,
            })
        }))
    }

    fn generate_structured<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        schema: &'a Value,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Value> {
        Box::pin(async move {
            let mut clone = req.clone();
            clone.structured_schema = Some(schema.clone());
            let resp = self.generate(&clone, cancel).await?;
            extract_json_object(&resp.content).ok_or_else(|| ProviderError::ApiError {
                provider: self.provider_id.clone(),
                status: 422,
                message: "Response did not contain valid JSON.".to_string(),
            })
        })
    }

    fn run_tool_exchange<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        self.generate(req, cancel)
    }

    fn embed<'a>(
        &'a self,
        model: &'a str,
        input: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Vec<f32>> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async move {
            let m = if model.trim().is_empty() {
                "text-embedding-3-small"
            } else {
                model
            };
            let payload = json!({ "model": m, "input": input });
            let mut http_req = self
                .http
                .post(format!("{}/embeddings", self.base_url))
                .json(&payload);
            if let Some(key) = &self.api_key {
                http_req = http_req.bearer_auth(key);
            }
            let resp = http_req
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            if status >= 400 {
                return Err(map_status_error(&self.provider_id, status, &text));
            }
            let val: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({}));
            let arr = val
                .pointer("/data/0/embedding")
                .and_then(|v| v.as_array())
                .ok_or_else(|| ProviderError::ApiError {
                    provider: self.provider_id.clone(),
                    status,
                    message: "Missing data[0].embedding in OpenAI embedding response.".to_string(),
                })?;
            Ok(arr
                .iter()
                .filter_map(|n| n.as_f64().map(|f| f as f32))
                .collect())
        }))
    }

    fn check_health<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, ProviderHealthReport> {
        Box::pin(async move {
            let start = Instant::now();
            match self.list_models(cancel).await {
                Ok(models) => Ok(ProviderHealthReport {
                    provider_id: self.provider_id.clone(),
                    kind: self.kind,
                    is_local: self.is_local_endpoint(),
                    healthy: true,
                    reachable: true,
                    credentials_present: self.api_key.is_some() || self.is_local_endpoint(),
                    models_discovered: models.len(),
                    latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                    message: format!("Connected ({} models available).", models.len()),
                }),
                Err(ProviderError::InvalidCredentials { reason, .. }) => Ok(ProviderHealthReport {
                    provider_id: self.provider_id.clone(),
                    kind: self.kind,
                    is_local: self.is_local_endpoint(),
                    healthy: false,
                    reachable: true,
                    credentials_present: self.api_key.is_some(),
                    models_discovered: 0,
                    latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                    message: reason,
                }),
                Err(e) => Ok(ProviderHealthReport {
                    provider_id: self.provider_id.clone(),
                    kind: self.kind,
                    is_local: self.is_local_endpoint(),
                    healthy: false,
                    reachable: false,
                    credentials_present: self.api_key.is_some() || self.is_local_endpoint(),
                    models_discovered: 0,
                    latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                    message: e.to_string(),
                }),
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Anthropic Messages Adapter
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct AnthropicAdapter {
    provider_id: String,
    base_url: String,
    default_model: String,
    api_key: String,
    http: Client,
}

impl crate::AIProvider for AnthropicAdapter {
    fn provider_id(&self) -> &str {
        &self.provider_id
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::Anthropic
    }

    fn is_local(&self) -> bool {
        false
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            supports_chat: true,
            supports_tools: true,
            supports_structured_json: true,
            supports_streaming: true,
            supports_vision: true,
            supports_embeddings: false,
            supports_audio: false,
            context_window: Some(200_000),
        }
    }

    fn list_models<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Vec<ProviderModelInfo>> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async {
            let resp = self
                .http
                .get(format!("{}/models", self.base_url))
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            if status >= 400 {
                return Err(map_status_error(&self.provider_id, status, &text));
            }
            let val: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({}));
            let list = val
                .get("data")
                .and_then(|d| d.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|m| m.get("id").and_then(|s| s.as_str()))
                        .map(|id| {
                            attach_pricing(
                                ProviderModelInfo {
                                    id: id.to_string(),
                                    display_name: id.to_string(),
                                    provider_id: self.provider_id.clone(),
                                    capabilities: self.capabilities(),
                                    pricing_per_1m_input_usd: None,
                                    pricing_per_1m_output_usd: None,
                                    pricing_updated_at: None,
                                },
                                ProviderKind::Anthropic,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(list)
        }))
    }

    fn get_model_info<'a>(
        &'a self,
        model_id: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, ProviderModelInfo> {
        Box::pin(async move {
            let list = self.list_models(cancel).await?;
            Ok(list
                .into_iter()
                .find(|m| m.id == model_id)
                .unwrap_or_else(|| {
                    attach_pricing(
                        ProviderModelInfo {
                            id: model_id.to_string(),
                            display_name: model_id.to_string(),
                            provider_id: self.provider_id.clone(),
                            capabilities: self.capabilities(),
                            pricing_per_1m_input_usd: None,
                            pricing_per_1m_output_usd: None,
                            pricing_updated_at: None,
                        },
                        ProviderKind::Anthropic,
                    )
                }))
        })
    }

    fn generate<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async {
            let start = Instant::now();
            let model = if req.model.trim().is_empty() {
                self.default_model.clone()
            } else {
                req.model.clone()
            };
            let system_parts: Vec<String> = req
                .messages
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.clone())
                .collect();
            let messages: Vec<Value> = req
                .messages
                .iter()
                .filter(|m| m.role != "system")
                .map(|m| {
                    let role = if m.role == "assistant" { "assistant" } else { "user" };
                    if m.role == "tool" {
                        json!({
                            "role": "user",
                            "content": [{
                                "type": "tool_result",
                                "tool_use_id": m.tool_call_id.clone().unwrap_or_else(|| "tool_0".to_string()),
                                "content": m.content
                            }]
                        })
                    } else if !m.images_base64.is_empty() {
                        let mut blocks = vec![json!({ "type": "text", "text": m.content })];
                        for b64 in &m.images_base64 {
                            blocks.push(json!({
                                "type": "image",
                                "source": { "type": "base64", "media_type": "image/png", "data": b64 }
                            }));
                        }
                        json!({ "role": role, "content": blocks })
                    } else {
                        json!({ "role": role, "content": m.content })
                    }
                })
                .collect();

            let mut payload = json!({
                "model": model,
                "max_tokens": req.max_tokens.unwrap_or(4096),
                "messages": messages,
            });
            if !system_parts.is_empty() {
                payload["system"] = json!(system_parts.join("\n\n"));
            }
            if let Some(t) = req.temperature {
                payload["temperature"] = json!(t);
            }
            if !req.tools.is_empty() {
                let tools: Vec<Value> = req
                    .tools
                    .iter()
                    .filter_map(|t| {
                        let f = t.get("function").unwrap_or(t);
                        let name = f.get("name")?.as_str()?;
                        Some(json!({
                            "name": name,
                            "description": f.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                            "input_schema": f.get("parameters").cloned().unwrap_or_else(|| json!({"type":"object"}))
                        }))
                    })
                    .collect();
                if !tools.is_empty() {
                    payload["tools"] = Value::Array(tools);
                }
            }

            let resp = self
                .http
                .post(format!("{}/messages", self.base_url))
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&payload)
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            if status >= 400 {
                return Err(map_status_error(&self.provider_id, status, &text));
            }
            let body: Value = serde_json::from_str(&text).map_err(|e| ProviderError::ApiError {
                provider: self.provider_id.clone(),
                status,
                message: format!("Invalid Anthropic JSON response: {e}"),
            })?;

            let mut out_text = Vec::new();
            let mut tool_calls = Vec::new();
            if let Some(blocks) = body.get("content").and_then(|v| v.as_array()) {
                for block in blocks {
                    match block.get("type").and_then(|v| v.as_str()) {
                        Some("text") => {
                            if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                                out_text.push(t.to_string());
                            }
                        }
                        Some("tool_use") => {
                            let id = block
                                .get("id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("tool_0")
                                .to_string();
                            let name = block
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .to_string();
                            let args = block.get("input").cloned().unwrap_or_else(|| json!({}));
                            tool_calls.push(UnifiedToolCall {
                                id,
                                name,
                                arguments: args,
                            });
                        }
                        _ => {}
                    }
                }
            }
            let in_t = body.pointer("/usage/input_tokens").and_then(|v| v.as_u64());
            let out_t = body
                .pointer("/usage/output_tokens")
                .and_then(|v| v.as_u64());
            let cache_t = body
                .pointer("/usage/cache_read_input_tokens")
                .and_then(|v| v.as_u64());

            Ok(UnifiedChatResponse {
                provider_id: self.provider_id.clone(),
                provider_kind: ProviderKind::Anthropic,
                model: body
                    .get("model")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&model)
                    .to_string(),
                is_local: false,
                fallback_used: false,
                content: out_text.join("\n"),
                tool_calls,
                usage: TokenUsage {
                    usage_available: in_t.is_some() || out_t.is_some(),
                    input_tokens: in_t,
                    output_tokens: out_t,
                    cached_tokens: cache_t,
                },
                estimated_cost_usd: None,
                pricing_updated_at: None,
                duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                privacy_preview: None,
            })
        }))
    }

    fn stream<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, (UnifiedChatResponse, Vec<StreamDelta>)> {
        Box::pin(collect_stream_deltas(self, req, cancel))
    }

    fn stream_events<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        tx: mpsc::Sender<StreamEvent>,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async move {
            let start = Instant::now();
            let model = if req.model.trim().is_empty() {
                self.default_model.clone()
            } else {
                req.model.clone()
            };
            let system_parts: Vec<String> = req
                .messages
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.clone())
                .collect();
            let messages: Vec<Value> = req
                .messages
                .iter()
                .filter(|m| m.role != "system")
                .map(|m| {
                    let role = if m.role == "assistant" { "assistant" } else { "user" };
                    if m.role == "tool" {
                        json!({
                            "role": "user",
                            "content": [{
                                "type": "tool_result",
                                "tool_use_id": m.tool_call_id.clone().unwrap_or_else(|| "tool_0".to_string()),
                                "content": m.content
                            }]
                        })
                    } else if !m.images_base64.is_empty() {
                        let mut blocks = vec![json!({ "type": "text", "text": m.content })];
                        for b64 in &m.images_base64 {
                            blocks.push(json!({
                                "type": "image",
                                "source": { "type": "base64", "media_type": "image/png", "data": b64 }
                            }));
                        }
                        json!({ "role": role, "content": blocks })
                    } else {
                        json!({ "role": role, "content": m.content })
                    }
                })
                .collect();

            let mut payload = json!({
                "model": model,
                "max_tokens": req.max_tokens.unwrap_or(4096),
                "messages": messages,
                "stream": true,
            });
            if !system_parts.is_empty() {
                payload["system"] = json!(system_parts.join("\n\n"));
            }
            if let Some(t) = req.temperature {
                payload["temperature"] = json!(t);
            }
            if !req.tools.is_empty() {
                let tools: Vec<Value> = req
                    .tools
                    .iter()
                    .filter_map(|t| {
                        let f = t.get("function").unwrap_or(t);
                        let name = f.get("name")?.as_str()?;
                        Some(json!({
                            "name": name,
                            "description": f.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                            "input_schema": f.get("parameters").cloned().unwrap_or_else(|| json!({"type":"object"}))
                        }))
                    })
                    .collect();
                if !tools.is_empty() {
                    payload["tools"] = Value::Array(tools);
                }
            }

            let resp = self
                .http
                .post(format!("{}/messages", self.base_url))
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&payload)
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            let status = resp.status().as_u16();
            if status >= 400 {
                let text = resp.text().await.unwrap_or_default();
                return Err(map_status_error(&self.provider_id, status, &text));
            }

            emit_stream_event(
                &tx,
                StreamEvent::Start {
                    provider_id: self.provider_id.clone(),
                    model: model.clone(),
                },
            )
            .await;

            let mut full_content = String::new();
            let mut final_model = model.clone();
            let mut in_t: Option<u64> = None;
            let mut out_t: Option<u64> = None;
            let mut cache_t: Option<u64> = None;
            let mut tool_blocks: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
            let mut tool_calls: Vec<UnifiedToolCall> = Vec::new();

            drive_sse_stream(&self.provider_id, resp, &tx, cancel, |sse, out_events| {
                let trimmed = sse.data.trim();
                if trimmed.is_empty() {
                    return Ok(false);
                }
                let val: Value = serde_json::from_str(trimmed).map_err(|e| {
                    let msg = format!("Malformed JSON in Anthropic SSE stream: {e}");
                    out_events.push(StreamEvent::Error {
                        message: msg.clone(),
                        retryable: false,
                    });
                    ProviderError::ApiError {
                        provider: self.provider_id.clone(),
                        status: 502,
                        message: msg,
                    }
                })?;

                let ev_type = sse
                    .event
                    .as_deref()
                    .or_else(|| val.get("type").and_then(|v| v.as_str()))
                    .unwrap_or("");
                match ev_type {
                    "ping" => {}
                    "error" => {
                        let msg = val
                            .pointer("/error/message")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Anthropic stream error")
                            .to_string();
                        out_events.push(StreamEvent::Error {
                            message: msg.clone(),
                            retryable: false,
                        });
                        return Err(ProviderError::ApiError {
                            provider: self.provider_id.clone(),
                            status: 502,
                            message: msg,
                        });
                    }
                    "message_start" => {
                        if let Some(m) = val.pointer("/message/model").and_then(|v| v.as_str()) {
                            final_model = m.to_string();
                        }
                        if let Some(v) = val.pointer("/message/usage/input_tokens").and_then(|v| v.as_u64()) {
                            in_t = Some(v);
                        }
                        if let Some(v) = val
                            .pointer("/message/usage/cache_read_input_tokens")
                            .and_then(|v| v.as_u64())
                        {
                            cache_t = Some(v);
                        }
                    }
                    "content_block_start" => {
                        let idx = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if let Some(block) = val.get("content_block") {
                            match block.get("type").and_then(|v| v.as_str()) {
                                Some("text") => {
                                    if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                                        if !t.is_empty() {
                                            full_content.push_str(t);
                                            out_events.push(StreamEvent::TextDelta {
                                                text: t.to_string(),
                                            });
                                        }
                                    }
                                }
                                Some("tool_use") => {
                                    let id = block
                                        .get("id")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("tool_0")
                                        .to_string();
                                    let name = block
                                        .get("name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or_default()
                                        .to_string();
                                    tool_blocks.insert(idx, (id.clone(), name.clone(), String::new()));
                                    out_events.push(StreamEvent::ToolCallStart {
                                        index: idx,
                                        id,
                                        name,
                                    });
                                }
                                _ => {}
                            }
                        }
                    }
                    "content_block_delta" => {
                        let idx = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if let Some(delta) = val.get("delta") {
                            match delta.get("type").and_then(|v| v.as_str()) {
                                Some("text_delta") => {
                                    if let Some(t) = delta.get("text").and_then(|v| v.as_str()) {
                                        if !t.is_empty() {
                                            full_content.push_str(t);
                                            out_events.push(StreamEvent::TextDelta {
                                                text: t.to_string(),
                                            });
                                        }
                                    }
                                }
                                Some("input_json_delta") => {
                                    if let Some(pj) =
                                        delta.get("partial_json").and_then(|v| v.as_str())
                                    {
                                        if let Some(entry) = tool_blocks.get_mut(&idx) {
                                            entry.2.push_str(pj);
                                            out_events.push(StreamEvent::ToolCallDelta {
                                                index: idx,
                                                id: entry.0.clone(),
                                                arguments_delta: pj.to_string(),
                                            });
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    "content_block_stop" => {
                        let idx = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if let Some((id, name, args_str)) = tool_blocks.remove(&idx) {
                            let args = if args_str.trim().is_empty() {
                                json!({})
                            } else {
                                serde_json::from_str::<Value>(&args_str).map_err(|e| {
                                    ProviderError::ApiError {
                                        provider: self.provider_id.clone(),
                                        status: 502,
                                        message: format!(
                                            "Malformed JSON arguments in Anthropic tool call '{name}': {e}"
                                        ),
                                    }
                                })?
                            };
                            out_events.push(StreamEvent::ToolCallComplete {
                                index: idx,
                                id: id.clone(),
                                name: name.clone(),
                                arguments: args.clone(),
                            });
                            tool_calls.push(UnifiedToolCall {
                                id,
                                name,
                                arguments: args,
                            });
                        }
                    }
                    "message_delta" => {
                        if let Some(reason) =
                            val.pointer("/delta/stop_reason").and_then(|v| v.as_str())
                        {
                            out_events.push(StreamEvent::FinishReason {
                                reason: reason.to_string(),
                            });
                        }
                        if let Some(v) = val.pointer("/usage/output_tokens").and_then(|v| v.as_u64())
                        {
                            out_t = Some(v);
                        }
                    }
                    "message_stop" => {
                        return Ok(true);
                    }
                    _ => {}
                }
                Ok(false)
            })
            .await?;

            let usage = TokenUsage {
                usage_available: in_t.is_some() || out_t.is_some(),
                input_tokens: in_t,
                output_tokens: out_t,
                cached_tokens: cache_t,
            };
            if usage.usage_available {
                emit_stream_event(
                    &tx,
                    StreamEvent::Usage {
                        usage: usage.clone(),
                    },
                )
                .await;
            }
            let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
            emit_stream_event(
                &tx,
                StreamEvent::Done {
                    full_text: full_content.clone(),
                    duration_ms,
                },
            )
            .await;

            Ok(UnifiedChatResponse {
                provider_id: self.provider_id.clone(),
                provider_kind: ProviderKind::Anthropic,
                model: final_model,
                is_local: false,
                fallback_used: false,
                content: full_content,
                tool_calls,
                usage,
                estimated_cost_usd: None,
                pricing_updated_at: None,
                duration_ms,
                privacy_preview: None,
            })
        }))
    }

    fn generate_structured<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        schema: &'a Value,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Value> {
        Box::pin(async move {
            let mut clone = req.clone();
            clone.messages.push(UnifiedChatMessage {
                role: "system".to_string(),
                content: format!(
                    "Return strictly valid JSON conforming to schema: {}",
                    schema
                ),
                images_base64: Vec::new(),
                tool_call_id: None,
                tool_calls: Vec::new(),
            });
            let resp = self.generate(&clone, cancel).await?;
            extract_json_object(&resp.content).ok_or_else(|| ProviderError::ApiError {
                provider: self.provider_id.clone(),
                status: 422,
                message: "Anthropic response did not contain valid JSON.".to_string(),
            })
        })
    }

    fn run_tool_exchange<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        self.generate(req, cancel)
    }

    fn embed<'a>(
        &'a self,
        model: &'a str,
        _input: &'a str,
        _cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Vec<f32>> {
        let model = model.to_string();
        Box::pin(async move {
            Err(ProviderError::UnsupportedCapability {
                provider: self.provider_id.clone(),
                model,
                capability: "embeddings".to_string(),
            })
        })
    }

    fn check_health<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, ProviderHealthReport> {
        Box::pin(async move {
            let start = Instant::now();
            match self.list_models(cancel).await {
                Ok(models) => Ok(ProviderHealthReport {
                    provider_id: self.provider_id.clone(),
                    kind: ProviderKind::Anthropic,
                    is_local: false,
                    healthy: true,
                    reachable: true,
                    credentials_present: !self.api_key.is_empty(),
                    models_discovered: models.len(),
                    latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                    message: format!("Anthropic reachable ({} models listed).", models.len()),
                }),
                Err(ProviderError::InvalidCredentials { reason, .. }) => Ok(ProviderHealthReport {
                    provider_id: self.provider_id.clone(),
                    kind: ProviderKind::Anthropic,
                    is_local: false,
                    healthy: false,
                    reachable: true,
                    credentials_present: !self.api_key.is_empty(),
                    models_discovered: 0,
                    latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                    message: reason,
                }),
                Err(e) => Ok(ProviderHealthReport {
                    provider_id: self.provider_id.clone(),
                    kind: ProviderKind::Anthropic,
                    is_local: false,
                    healthy: false,
                    reachable: false,
                    credentials_present: !self.api_key.is_empty(),
                    models_discovered: 0,
                    latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                    message: e.to_string(),
                }),
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Google Gemini Adapter
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct GeminiAdapter {
    provider_id: String,
    base_url: String,
    default_model: String,
    api_key: String,
    http: Client,
}

impl crate::AIProvider for GeminiAdapter {
    fn provider_id(&self) -> &str {
        &self.provider_id
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::Gemini
    }

    fn is_local(&self) -> bool {
        false
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            supports_chat: true,
            supports_tools: true,
            supports_structured_json: true,
            supports_streaming: true,
            supports_vision: true,
            supports_embeddings: true,
            supports_audio: true,
            context_window: Some(1_000_000),
        }
    }

    fn list_models<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Vec<ProviderModelInfo>> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async {
            let resp = self
                .http
                .get(format!("{}/models", self.base_url))
                .header("x-goog-api-key", &self.api_key)
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            if status >= 400 {
                return Err(map_status_error(&self.provider_id, status, &text));
            }
            let val: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({}));
            let list = val
                .get("models")
                .and_then(|d| d.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|m| m.get("name").and_then(|s| s.as_str()))
                        .map(|raw_name| {
                            let id = raw_name
                                .strip_prefix("models/")
                                .unwrap_or(raw_name)
                                .to_string();
                            attach_pricing(
                                ProviderModelInfo {
                                    display_name: id.clone(),
                                    id,
                                    provider_id: self.provider_id.clone(),
                                    capabilities: self.capabilities(),
                                    pricing_per_1m_input_usd: None,
                                    pricing_per_1m_output_usd: None,
                                    pricing_updated_at: None,
                                },
                                ProviderKind::Gemini,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(list)
        }))
    }

    fn get_model_info<'a>(
        &'a self,
        model_id: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, ProviderModelInfo> {
        Box::pin(async move {
            let models = self.list_models(cancel).await?;
            Ok(models
                .into_iter()
                .find(|m| m.id == model_id)
                .unwrap_or_else(|| {
                    attach_pricing(
                        ProviderModelInfo {
                            id: model_id.to_string(),
                            display_name: model_id.to_string(),
                            provider_id: self.provider_id.clone(),
                            capabilities: self.capabilities(),
                            pricing_per_1m_input_usd: None,
                            pricing_per_1m_output_usd: None,
                            pricing_updated_at: None,
                        },
                        ProviderKind::Gemini,
                    )
                }))
        })
    }

    fn generate<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async {
            let start = Instant::now();
            let model = if req.model.trim().is_empty() {
                self.default_model.clone()
            } else {
                req.model.clone()
            };
            let system_parts: Vec<String> = req
                .messages
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.clone())
                .collect();
            let contents: Vec<Value> = req
                .messages
                .iter()
                .filter(|m| m.role != "system")
                .map(|m| {
                    let role = if m.role == "assistant" {
                        "model"
                    } else {
                        "user"
                    };
                    let mut parts = vec![json!({ "text": m.content })];
                    for b64 in &m.images_base64 {
                        parts.push(json!({
                            "inlineData": { "mimeType": "image/png", "data": b64 }
                        }));
                    }
                    json!({ "role": role, "parts": parts })
                })
                .collect();

            let mut payload = json!({ "contents": contents });
            if !system_parts.is_empty() {
                payload["systemInstruction"] = json!({
                    "parts": [{ "text": system_parts.join("\n\n") }]
                });
            }
            let mut gen_cfg = json!({});
            if let Some(t) = req.temperature {
                gen_cfg["temperature"] = json!(t);
            }
            if let Some(m) = req.max_tokens {
                gen_cfg["maxOutputTokens"] = json!(m);
            }
            if let Some(schema) = &req.structured_schema {
                gen_cfg["responseMimeType"] = json!("application/json");
                gen_cfg["responseSchema"] = schema.clone();
            }
            if gen_cfg.as_object().is_some_and(|o| !o.is_empty()) {
                payload["generationConfig"] = gen_cfg;
            }
            if !req.tools.is_empty() {
                let decls: Vec<Value> = req
                    .tools
                    .iter()
                    .filter_map(|t| {
                        let f = t.get("function").unwrap_or(t);
                        let name = f.get("name")?.as_str()?;
                        Some(json!({
                            "name": name,
                            "description": f.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                            "parameters": f.get("parameters").cloned().unwrap_or_else(|| json!({"type":"OBJECT"}))
                        }))
                    })
                    .collect();
                if !decls.is_empty() {
                    payload["tools"] = json!([{ "functionDeclarations": decls }]);
                }
            }

            let resp = self
                .http
                .post(format!("{}/models/{model}:generateContent", self.base_url))
                .header("x-goog-api-key", &self.api_key)
                .json(&payload)
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            if status >= 400 {
                return Err(map_status_error(&self.provider_id, status, &text));
            }
            let body: Value = serde_json::from_str(&text).map_err(|e| ProviderError::ApiError {
                provider: self.provider_id.clone(),
                status,
                message: format!("Invalid Gemini JSON response: {e}"),
            })?;

            let mut texts = Vec::new();
            let mut tool_calls = Vec::new();
            if let Some(parts) = body
                .pointer("/candidates/0/content/parts")
                .and_then(|v| v.as_array())
            {
                for (i, part) in parts.iter().enumerate() {
                    if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                        texts.push(t.to_string());
                    }
                    if let Some(fc) = part.get("functionCall") {
                        let name = fc
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string();
                        let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                        tool_calls.push(UnifiedToolCall {
                            id: format!("gemini_call_{i}"),
                            name,
                            arguments: args,
                        });
                    }
                }
            }

            let in_t = body
                .pointer("/usageMetadata/promptTokenCount")
                .and_then(|v| v.as_u64());
            let out_t = body
                .pointer("/usageMetadata/candidatesTokenCount")
                .and_then(|v| v.as_u64());
            let cache_t = body
                .pointer("/usageMetadata/cachedContentTokenCount")
                .and_then(|v| v.as_u64());

            Ok(UnifiedChatResponse {
                provider_id: self.provider_id.clone(),
                provider_kind: ProviderKind::Gemini,
                model,
                is_local: false,
                fallback_used: false,
                content: texts.join("\n"),
                tool_calls,
                usage: TokenUsage {
                    usage_available: in_t.is_some() || out_t.is_some(),
                    input_tokens: in_t,
                    output_tokens: out_t,
                    cached_tokens: cache_t,
                },
                estimated_cost_usd: None,
                pricing_updated_at: None,
                duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                privacy_preview: None,
            })
        }))
    }

    fn stream<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, (UnifiedChatResponse, Vec<StreamDelta>)> {
        Box::pin(collect_stream_deltas(self, req, cancel))
    }

    fn stream_events<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        tx: mpsc::Sender<StreamEvent>,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async move {
            let start = Instant::now();
            let model = if req.model.trim().is_empty() {
                self.default_model.clone()
            } else {
                req.model.clone()
            };
            let system_parts: Vec<String> = req
                .messages
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.clone())
                .collect();
            let contents: Vec<Value> = req
                .messages
                .iter()
                .filter(|m| m.role != "system")
                .map(|m| {
                    let role = if m.role == "assistant" {
                        "model"
                    } else {
                        "user"
                    };
                    let mut parts = vec![json!({ "text": m.content })];
                    for b64 in &m.images_base64 {
                        parts.push(json!({
                            "inlineData": { "mimeType": "image/png", "data": b64 }
                        }));
                    }
                    json!({ "role": role, "parts": parts })
                })
                .collect();

            let mut payload = json!({ "contents": contents });
            if !system_parts.is_empty() {
                payload["systemInstruction"] = json!({
                    "parts": [{ "text": system_parts.join("\n\n") }]
                });
            }
            let mut gen_cfg = json!({});
            if let Some(t) = req.temperature {
                gen_cfg["temperature"] = json!(t);
            }
            if let Some(m) = req.max_tokens {
                gen_cfg["maxOutputTokens"] = json!(m);
            }
            if let Some(schema) = &req.structured_schema {
                gen_cfg["responseMimeType"] = json!("application/json");
                gen_cfg["responseSchema"] = schema.clone();
            }
            if gen_cfg.as_object().is_some_and(|o| !o.is_empty()) {
                payload["generationConfig"] = gen_cfg;
            }
            if !req.tools.is_empty() {
                let decls: Vec<Value> = req
                    .tools
                    .iter()
                    .filter_map(|t| {
                        let f = t.get("function").unwrap_or(t);
                        let name = f.get("name")?.as_str()?;
                        Some(json!({
                            "name": name,
                            "description": f.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                            "parameters": f.get("parameters").cloned().unwrap_or_else(|| json!({"type":"OBJECT"}))
                        }))
                    })
                    .collect();
                if !decls.is_empty() {
                    payload["tools"] = json!([{ "functionDeclarations": decls }]);
                }
            }

            let resp = self
                .http
                .post(format!(
                    "{}/models/{model}:streamGenerateContent?alt=sse",
                    self.base_url
                ))
                .header("x-goog-api-key", &self.api_key)
                .json(&payload)
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            let status = resp.status().as_u16();
            if status >= 400 {
                let text = resp.text().await.unwrap_or_default();
                return Err(map_status_error(&self.provider_id, status, &text));
            }

            emit_stream_event(
                &tx,
                StreamEvent::Start {
                    provider_id: self.provider_id.clone(),
                    model: model.clone(),
                },
            )
            .await;

            let mut full_content = String::new();
            let mut tool_calls = Vec::new();
            let mut usage = TokenUsage::default();
            let mut call_seq = 0usize;

            drive_sse_stream(&self.provider_id, resp, &tx, cancel, |sse, out_events| {
                let trimmed = sse.data.trim();
                if trimmed.is_empty() {
                    return Ok(false);
                }
                let val: Value = serde_json::from_str(trimmed).map_err(|e| {
                    let msg = format!("Malformed JSON in Gemini SSE stream: {e}");
                    out_events.push(StreamEvent::Error {
                        message: msg.clone(),
                        retryable: false,
                    });
                    ProviderError::ApiError {
                        provider: self.provider_id.clone(),
                        status: 502,
                        message: msg,
                    }
                })?;

                if let Some(err_obj) = val.get("error") {
                    let msg = err_obj
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Gemini streaming API error")
                        .to_string();
                    out_events.push(StreamEvent::Error {
                        message: msg.clone(),
                        retryable: false,
                    });
                    return Err(ProviderError::ApiError {
                        provider: self.provider_id.clone(),
                        status: 502,
                        message: msg,
                    });
                }

                if let Some(parts) = val
                    .pointer("/candidates/0/content/parts")
                    .and_then(|v| v.as_array())
                {
                    for part in parts {
                        if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                            if !t.is_empty() {
                                full_content.push_str(t);
                                out_events.push(StreamEvent::TextDelta {
                                    text: t.to_string(),
                                });
                            }
                        }
                        if let Some(fc) = part.get("functionCall") {
                            let idx = call_seq;
                            call_seq += 1;
                            let id = format!("gemini_call_{idx}");
                            let name = fc
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .to_string();
                            let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                            out_events.push(StreamEvent::ToolCallStart {
                                index: idx,
                                id: id.clone(),
                                name: name.clone(),
                            });
                            out_events.push(StreamEvent::ToolCallComplete {
                                index: idx,
                                id: id.clone(),
                                name: name.clone(),
                                arguments: args.clone(),
                            });
                            tool_calls.push(UnifiedToolCall {
                                id,
                                name,
                                arguments: args,
                            });
                        }
                    }
                }

                if let Some(reason) = val
                    .pointer("/candidates/0/finishReason")
                    .and_then(|v| v.as_str())
                {
                    if !reason.is_empty() {
                        out_events.push(StreamEvent::FinishReason {
                            reason: reason.to_string(),
                        });
                    }
                }

                if let Some(u) = val.get("usageMetadata") {
                    let in_t = u.get("promptTokenCount").and_then(|v| v.as_u64());
                    let out_t = u.get("candidatesTokenCount").and_then(|v| v.as_u64());
                    let cache_t = u.get("cachedContentTokenCount").and_then(|v| v.as_u64());
                    usage = TokenUsage {
                        usage_available: in_t.is_some() || out_t.is_some(),
                        input_tokens: in_t,
                        output_tokens: out_t,
                        cached_tokens: cache_t,
                    };
                    if usage.usage_available {
                        out_events.push(StreamEvent::Usage {
                            usage: usage.clone(),
                        });
                    }
                }
                Ok(false)
            })
            .await?;

            let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
            emit_stream_event(
                &tx,
                StreamEvent::Done {
                    full_text: full_content.clone(),
                    duration_ms,
                },
            )
            .await;

            Ok(UnifiedChatResponse {
                provider_id: self.provider_id.clone(),
                provider_kind: ProviderKind::Gemini,
                model,
                is_local: false,
                fallback_used: false,
                content: full_content,
                tool_calls,
                usage,
                estimated_cost_usd: None,
                pricing_updated_at: None,
                duration_ms,
                privacy_preview: None,
            })
        }))
    }

    fn generate_structured<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        schema: &'a Value,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Value> {
        Box::pin(async move {
            let mut clone = req.clone();
            clone.structured_schema = Some(schema.clone());
            let resp = self.generate(&clone, cancel).await?;
            extract_json_object(&resp.content).ok_or_else(|| ProviderError::ApiError {
                provider: self.provider_id.clone(),
                status: 422,
                message: "Gemini response did not contain valid JSON.".to_string(),
            })
        })
    }

    fn run_tool_exchange<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse> {
        self.generate(req, cancel)
    }

    fn embed<'a>(
        &'a self,
        model: &'a str,
        input: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Vec<f32>> {
        Box::pin(check_cancelled(&self.provider_id, cancel, async move {
            let m = if model.trim().is_empty() {
                "text-embedding-004"
            } else {
                model
            };
            let payload = json!({
                "model": format!("models/{m}"),
                "content": { "parts": [{ "text": input }] }
            });
            let resp = self
                .http
                .post(format!("{}/models/{m}:embedContent", self.base_url))
                .header("x-goog-api-key", &self.api_key)
                .json(&payload)
                .send()
                .await
                .map_err(|e| map_reqwest_err(&self.provider_id, e))?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            if status >= 400 {
                return Err(map_status_error(&self.provider_id, status, &text));
            }
            let val: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({}));
            let arr = val
                .pointer("/embedding/values")
                .and_then(|v| v.as_array())
                .ok_or_else(|| ProviderError::ApiError {
                    provider: self.provider_id.clone(),
                    status,
                    message: "Missing embedding.values in Gemini response.".to_string(),
                })?;
            Ok(arr
                .iter()
                .filter_map(|n| n.as_f64().map(|f| f as f32))
                .collect())
        }))
    }

    fn check_health<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, ProviderHealthReport> {
        Box::pin(async move {
            let start = Instant::now();
            match self.list_models(cancel).await {
                Ok(models) => Ok(ProviderHealthReport {
                    provider_id: self.provider_id.clone(),
                    kind: ProviderKind::Gemini,
                    is_local: false,
                    healthy: true,
                    reachable: true,
                    credentials_present: !self.api_key.is_empty(),
                    models_discovered: models.len(),
                    latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                    message: format!("Gemini reachable ({} models discovered).", models.len()),
                }),
                Err(ProviderError::InvalidCredentials { reason, .. }) => Ok(ProviderHealthReport {
                    provider_id: self.provider_id.clone(),
                    kind: ProviderKind::Gemini,
                    is_local: false,
                    healthy: false,
                    reachable: true,
                    credentials_present: !self.api_key.is_empty(),
                    models_discovered: 0,
                    latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                    message: reason,
                }),
                Err(e) => Ok(ProviderHealthReport {
                    provider_id: self.provider_id.clone(),
                    kind: ProviderKind::Gemini,
                    is_local: false,
                    healthy: false,
                    reachable: false,
                    credentials_present: !self.api_key.is_empty(),
                    models_discovered: 0,
                    latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                    message: e.to_string(),
                }),
            }
        })
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod ollama_adapter_tests {
    use super::*;
    use crate::AIProvider;

    #[test]
    fn ollama_adapter_enforces_4096_context_and_role_defaults() {
        let adapter = OllamaProviderAdapter::new(
            "ollama_local".to_string(),
            "http://localhost:11434".to_string(),
            "qwen3.5:4b".to_string(),
        );
        assert_eq!(adapter.capabilities().context_window, Some(4096));

        let chat_req = UnifiedChatRequest {
            task_role: TaskRole::DefaultChat,
            model: String::new(),
            messages: vec![UnifiedChatMessage {
                role: "user".to_string(),
                content: "hello".to_string(),
                images_base64: Vec::new(),
                tool_call_id: None,
                tool_calls: Vec::new(),
            }],
            tools: Vec::new(),
            structured_schema: None,
            temperature: None,
            max_tokens: None,
            has_file_attachments: false,
            has_image_attachments: false,
            uses_profile_memory: false,
            cloud_confirmed: false,
        };
        let built_chat = OllamaProviderAdapter::build_ollama_req(
            &chat_req,
            adapter.effective_model(&chat_req).to_string(),
        );
        assert_eq!(built_chat.model, "qwen3.5:4b");
        assert_eq!(built_chat.num_ctx, 4096);
        assert_eq!(built_chat.think, Some(false));
        assert!((built_chat.temperature - 0.7).abs() < f32::EPSILON);

        let mut coding_req = chat_req.clone();
        coding_req.task_role = TaskRole::Coding;
        coding_req.model = "mimo-v2.6".to_string();
        let built_coding = OllamaProviderAdapter::build_ollama_req(&coding_req, "mimo-v2.6".into());
        assert_eq!(built_coding.num_ctx, 4096);
        assert_eq!(built_coding.think, Some(false));
        assert!((built_coding.temperature - 0.2).abs() < f32::EPSILON);
    }
}
