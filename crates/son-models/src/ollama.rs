//! Resilient async Ollama REST client (`/api/chat`, `/api/embed`, `/api/tags`, `/api/show`).
//!
//! Role in SON architecture:
//! - Executes local chat, NDJSON token streaming, vision probes, and batched embeddings
//!   on behalf of `ModelResourceManager`, `SonOrchestrator` (`son-core`), `SonVision`,
//!   and `WorkflowEngine`.
//!
//! Inputs/outputs:
//! - Accepts `ChatRequest` / model + input slices and emits `ChatResponse`, `StreamChunk`,
//!   `ModelMetadata`, `VisionProbeResult`, or `Vec<Vec<f32>>` embeddings.
//!
//! Crucial invariants:
//! - `embed` deduplicates intra-batch duplicates AND coalesces concurrent cross-task
//!   cache misses via `inflight_embeds` (`tokio::sync::watch`) with an RAII `InflightCleanup`
//!   guard so canceled leaders never strand follower tasks.
//! - Cache keys include `(model, revision, api_version, normalize, sha256(text))` so
//!   model updates via `set_model_revision` never serve stale embeddings.
//! - `post_json_with_retry` skips retry backoff on 4xx/OOM/not-found errors and on
//!   immediate loopback connection-refused errors.

use futures_util::StreamExt;
use lru::LruCache;
use parking_lot::Mutex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::mpsc;

const RETRY_DELAYS_MS: &[u64] = &[500, 1000, 2000];
const HEALTH_CACHE_TTL_SECS: f64 = 30.0;
const MODELS_CACHE_TTL_SECS: f64 = 5.0;
const EMBED_CACHE_CAPACITY: usize = 1024;
const MAX_CACHED_EMBED_TEXT_BYTES: usize = 256 * 1024;
const EMBED_API_VERSION: &str = "api/embed/v1";
const DEFAULT_CHAT_KEEP_ALIVE: &str = "15m";
const DEFAULT_EMBED_KEEP_ALIVE: &str = "60s";

fn is_loopback_base_url(base_url: &str) -> bool {
    let host_part = base_url
        .split("://")
        .nth(1)
        .unwrap_or(base_url)
        .split('/')
        .next()
        .unwrap_or_default();
    let host = if let Some(rest) = host_part.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        host_part.split(':').next().unwrap_or_default()
    };
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

#[derive(Deserialize)]
struct StreamNdjsonMessage {
    #[serde(default, deserialize_with = "de_null_string")]
    content: String,
    #[serde(default, deserialize_with = "de_null_vec")]
    tool_calls: Vec<OllamaToolCall>,
}

#[derive(Deserialize)]
struct StreamNdjsonChunk {
    #[serde(default)]
    message: Option<StreamNdjsonMessage>,
    #[serde(default)]
    done: bool,
}

/// Typed failures raised while communicating with the local Ollama server.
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

fn de_null_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

fn de_null_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

/// Single message turn in an Ollama `/api/chat` conversation (supports optional images and tool calls).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    #[serde(default, deserialize_with = "de_null_string")]
    pub role: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub content: String,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "de_null_vec"
    )]
    pub images: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "de_null_vec"
    )]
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

/// Parameters for a single Ollama `/api/chat` or streaming invocation.
#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<Value>,
    pub temperature: f32,
    pub num_ctx: usize,
    pub think: Option<bool>,
}

/// Completed chat response including measured time-to-first-token (`ttft_ms`) and total latency.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatResponse {
    pub model: String,
    pub message: ChatMessage,
    pub ttft_ms: f64,
    pub total_ms: f64,
}

/// Incremental token delta emitted over an `mpsc::Sender` during `chat_stream`.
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

/// Counters tracking LRU hits, misses, evictions, and cross-task coalesced misses.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EmbedCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub inflight_coalesced: u64,
    pub invalidations: u64,
    pub entries: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct EmbedCacheKey {
    model: String,
    revision: String,
    api_version: &'static str,
    normalize: bool,
    text_hash: [u8; 32],
}

type InflightSender = tokio::sync::watch::Sender<Option<Result<Vec<f32>, String>>>;
type InflightReceiver = tokio::sync::watch::Receiver<Option<Result<Vec<f32>, String>>>;

struct EmbedCacheState {
    lru: LruCache<EmbedCacheKey, Vec<f32>>,
    stats: EmbedCacheStats,
}

/// Resilient async Ollama REST client with exponential backoff, TTFT measurement,
/// tool-calling, NDJSON streaming, vision inputs, and stampede-safe cached embeddings.
pub struct OllamaClient {
    base_url: String,
    http: Client,
    health_cache: Mutex<Option<(Instant, bool)>>,
    models_cache: Mutex<Option<(Instant, Vec<String>)>>,
    model_revisions: Mutex<HashMap<String, String>>,
    embed_cache: Mutex<EmbedCacheState>,
    inflight_embeds: Mutex<HashMap<EmbedCacheKey, Arc<InflightSender>>>,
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
        let connect_ms = if is_loopback_base_url(&clean) { 250 } else { 600 };
        let http = Client::builder()
            .connect_timeout(Duration::from_millis(connect_ms))
            .timeout(Duration::from_secs(120))
            .redirect(reqwest::redirect::Policy::none())
            .tcp_nodelay(true)
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_else(|_| Client::new());
        let cap = NonZeroUsize::new(EMBED_CACHE_CAPACITY).unwrap_or(NonZeroUsize::MIN);
        Self {
            base_url: clean,
            http,
            health_cache: Mutex::new(None),
            models_cache: Mutex::new(None),
            model_revisions: Mutex::new(HashMap::new()),
            embed_cache: Mutex::new(EmbedCacheState {
                lru: LruCache::new(cap),
                stats: EmbedCacheStats::default(),
            }),
            inflight_embeds: Mutex::new(HashMap::new()),
        }
    }

    /// Record a model revision identifier so future `embed` cache lookups isolate revisions.
    pub fn set_model_revision(&self, model: &str, revision: impl Into<String>) {
        self.model_revisions
            .lock()
            .insert(model.to_string(), revision.into());
    }

    pub fn invalidate_embed_cache(&self) {
        let mut guard = self.embed_cache.lock();
        guard.lru.clear();
        guard.stats.entries = 0;
        guard.stats.invalidations += 1;
    }

    pub fn embed_cache_stats(&self) -> EmbedCacheStats {
        let guard = self.embed_cache.lock();
        let mut stats = guard.stats.clone();
        stats.entries = guard.lru.len();
        stats
    }

    /// Cached `/api/tags` probe avoiding repeated HTTP pings within `HEALTH_CACHE_TTL_SECS`.
    pub async fn is_healthy(&self) -> bool {
        {
            let guard = self.health_cache.lock();
            if let Some((ts, ok)) = *guard {
                if ts.elapsed().as_secs_f64() < HEALTH_CACHE_TTL_SECS {
                    return ok;
                }
            }
        }
        let probe_ms = if is_loopback_base_url(&self.base_url) {
            300
        } else {
            900
        };
        let ok = self
            .http
            .get(format!("{}/api/tags", self.base_url))
            .timeout(Duration::from_millis(probe_ms))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success());
        *self.health_cache.lock() = Some((Instant::now(), ok));
        ok
    }

    /// Fetch installed model names from `/api/tags` and refresh both health and models caches.
    pub async fn list_models(&self) -> Result<Vec<String>, OllamaError> {
        let resp = self
            .http
            .get(format!("{}/api/tags", self.base_url))
            .timeout(Duration::from_millis(1200))
            .send()
            .await
            .map_err(|e| {
                *self.health_cache.lock() = Some((Instant::now(), false));
                OllamaError::Unreachable(e.to_string())
            })?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let txt = resp.text().await.unwrap_or_default();
            return Err(OllamaError::ApiError(code, txt));
        }
        let body: Value = resp.json().await?;
        let names: Vec<String> = body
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
        let now = Instant::now();
        *self.health_cache.lock() = Some((now, true));
        *self.models_cache.lock() = Some((now, names.clone()));
        Ok(names)
    }

    /// Short-TTL cached `/api/tags` model list for rapid health/capability checks.
    pub async fn list_models_cached(&self) -> Result<Vec<String>, OllamaError> {
        {
            let guard = self.models_cache.lock();
            if let Some((ts, ref cached)) = *guard {
                if ts.elapsed().as_secs_f64() < MODELS_CACHE_TTL_SECS {
                    return Ok(cached.clone());
                }
            }
        }
        // Short-circuit if a recent probe already proved Ollama unreachable within the TTL window.
        if let Some((ts, false)) = *self.health_cache.lock() {
            if ts.elapsed().as_secs_f64() < MODELS_CACHE_TTL_SECS {
                return Err(OllamaError::Unreachable(
                    "Ollama cached unreachable within probe TTL".to_string(),
                ));
            }
        }
        self.list_models().await
    }

    /// Query `/api/show` for architecture, capabilities, and context length metadata.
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

    /// Compute embeddings with 3-tier deduplication: LRU cache hit, intra-batch dedup, and cross-task inflight coalescing.
    pub async fn embed(
        &self,
        model: &str,
        inputs: &[String],
    ) -> Result<Vec<Vec<f32>>, OllamaError> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }

        let revision = self
            .model_revisions
            .lock()
            .get(model)
            .cloned()
            .unwrap_or_default();

        let mut results: Vec<Option<Vec<f32>>> = vec![None; inputs.len()];
        let mut unique_misses: HashMap<EmbedCacheKey, usize> = HashMap::new();
        let mut leader_keys: Vec<EmbedCacheKey> = Vec::new();
        let mut leader_texts: Vec<String> = Vec::new();
        let mut leader_slots: Vec<Vec<usize>> = Vec::new();
        let mut leader_senders: Vec<Arc<InflightSender>> = Vec::new();
        let mut follower_waits: Vec<(Vec<usize>, InflightReceiver)> = Vec::new();

        // Partition all requested inputs into cache hits, intra-batch duplicates,
        // cross-task inflight followers, and new leader fetches under a brief lock.
        {
            let mut cache_state = self.embed_cache.lock();
            let mut inflight = self.inflight_embeds.lock();
            for (idx, text) in inputs.iter().enumerate() {
                let text_hash: [u8; 32] = Sha256::digest(text.as_bytes()).into();
                let key = EmbedCacheKey {
                    model: model.to_string(),
                    revision: revision.clone(),
                    api_version: EMBED_API_VERSION,
                    normalize: false,
                    text_hash,
                };
                if let Some(cached) = cache_state.lru.get(&key) {
                    let vec_clone = cached.clone();
                    cache_state.stats.hits += 1;
                    results[idx] = Some(vec_clone);
                } else if let Some(&leader_idx) = unique_misses.get(&key) {
                    // Coalesce duplicate input appearing earlier in the same `inputs` slice.
                    leader_slots[leader_idx].push(idx);
                } else if let Some(tx) = inflight.get(&key) {
                    // Coalesce with an identical miss already in flight from another async task.
                    cache_state.stats.inflight_coalesced += 1;
                    follower_waits.push((vec![idx], tx.subscribe()));
                } else {
                    cache_state.stats.misses += 1;
                    let (tx, _rx) = tokio::sync::watch::channel(None);
                    let tx_arc = Arc::new(tx);
                    inflight.insert(key.clone(), Arc::clone(&tx_arc));
                    let miss_idx = leader_texts.len();
                    unique_misses.insert(key.clone(), miss_idx);
                    leader_keys.push(key);
                    leader_texts.push(text.clone());
                    leader_slots.push(vec![idx]);
                    leader_senders.push(tx_arc);
                }
            }
        }

        // Guard ensures inflight entries are cleaned up and followers notified on any early error/drop.
        struct InflightCleanup<'a> {
            client: &'a OllamaClient,
            keys: Vec<EmbedCacheKey>,
            senders: Vec<Arc<InflightSender>>,
            finished: bool,
        }
        impl Drop for InflightCleanup<'_> {
            fn drop(&mut self) {
                if !self.finished {
                    let mut inflight = self.client.inflight_embeds.lock();
                    for k in &self.keys {
                        inflight.remove(k);
                    }
                    drop(inflight);
                    for s in &self.senders {
                        let _ = s.send(Some(Err("Embedding leader interrupted".to_string())));
                    }
                }
            }
        }

        if !leader_texts.is_empty() {
            let mut guard = InflightCleanup {
                client: self,
                keys: leader_keys.clone(),
                senders: leader_senders.clone(),
                finished: false,
            };

            let payload = json!({
                "model": model,
                "input": leader_texts,
                "keep_alive": DEFAULT_EMBED_KEEP_ALIVE,
            });
            let resp_res = self.post_json_with_retry("/api/embed", &payload).await;
            let body = match resp_res {
                Ok(v) => v,
                Err(e) => {
                    let msg = e.to_string();
                    self.inflight_embeds
                        .lock()
                        .retain(|k, _| !guard.keys.contains(k));
                    for s in &guard.senders {
                        let _ = s.send(Some(Err(msg.clone())));
                    }
                    guard.finished = true;
                    return Err(e);
                }
            };

            let arr = body
                .get("embeddings")
                .and_then(|v| v.as_array())
                .ok_or_else(|| {
                    OllamaError::ApiError(500, "Missing embeddings array".to_string())
                })?;

            let mut fetched = Vec::with_capacity(arr.len());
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
                if !floats.iter().all(|x| x.is_finite()) {
                    let msg = "Malformed non-finite embedding value returned by Ollama";
                    self.inflight_embeds
                        .lock()
                        .retain(|k, _| !guard.keys.contains(k));
                    for s in &guard.senders {
                        let _ = s.send(Some(Err(msg.to_string())));
                    }
                    guard.finished = true;
                    return Err(OllamaError::ApiError(502, msg.to_string()));
                }
                fetched.push(floats);
            }

            if fetched.len() != guard.keys.len() {
                let msg = format!(
                    "Ollama returned {} embeddings for {} requested inputs",
                    fetched.len(),
                    guard.keys.len()
                );
                self.inflight_embeds
                    .lock()
                    .retain(|k, _| !guard.keys.contains(k));
                for s in &guard.senders {
                    let _ = s.send(Some(Err(msg.clone())));
                }
                guard.finished = true;
                return Err(OllamaError::ApiError(502, msg));
            }

            // Populate LRU cache (bounded by text size) and wake all waiting followers/slots.
            {
                let mut cache_state = self.embed_cache.lock();
                let mut inflight = self.inflight_embeds.lock();
                for (((key, text), slots), (tx, vec)) in guard
                    .keys
                    .iter()
                    .zip(leader_texts.iter())
                    .zip(leader_slots)
                    .zip(guard.senders.iter().zip(fetched))
                {
                    inflight.remove(key);
                    if !vec.is_empty() && text.len() <= MAX_CACHED_EMBED_TEXT_BYTES {
                        if cache_state.lru.len() >= EMBED_CACHE_CAPACITY
                            && !cache_state.lru.contains(key)
                        {
                            cache_state.stats.evictions += 1;
                        }
                        cache_state.lru.put(key.clone(), vec.clone());
                        cache_state.stats.entries = cache_state.lru.len();
                    }
                    let _ = tx.send(Some(Ok(vec.clone())));
                    for slot in slots {
                        results[slot] = Some(vec.clone());
                    }
                }
            }
            guard.finished = true;
        }

        // Await any coalesced concurrent misses led by another task
        for (slots, mut rx) in follower_waits {
            loop {
                if let Some(outcome) = rx.borrow().clone() {
                    let vec = outcome.map_err(|msg| OllamaError::ApiError(502, msg))?;
                    for slot in slots {
                        results[slot] = Some(vec.clone());
                    }
                    break;
                }
                if rx.changed().await.is_err() {
                    return Err(OllamaError::Unreachable(
                        "Inflight embedding leader dropped".to_string(),
                    ));
                }
            }
        }

        Ok(results.into_iter().map(Option::unwrap_or_default).collect())
    }

    /// Execute a non-streaming `/api/chat` call with bounded retry backoff.
    pub async fn chat(&self, req: &ChatRequest) -> Result<ChatResponse, OllamaError> {
        let start = Instant::now();
        let mut payload = json!({
            "model": req.model,
            "messages": req.messages,
            "stream": false,
            "keep_alive": DEFAULT_CHAT_KEEP_ALIVE,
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
        let raw_msg = body
            .get("message")
            .cloned()
            .unwrap_or_else(|| json!({"role": "assistant", "content": ""}));
        let msg: ChatMessage = serde_json::from_value(raw_msg).map_err(|e| {
            OllamaError::ApiError(502, format!("Malformed chat message payload: {e}"))
        })?;

        Ok(ChatResponse {
            model: req.model.clone(),
            message: msg,
            ttft_ms: total_ms,
            total_ms,
        })
    }

    /// Best-effort pre-warm of an Ollama model into VRAM without generating output tokens.
    pub async fn warm_model(&self, model: &str, keep_alive: &str) -> Result<(), OllamaError> {
        let payload = json!({
            "model": model,
            "messages": [],
            "keep_alive": keep_alive,
        });
        let resp = self
            .http
            .post(format!("{}/api/chat", self.base_url))
            .timeout(Duration::from_secs(60))
            .json(&payload)
            .send()
            .await
            .map_err(|e| OllamaError::Unreachable(e.to_string()))?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let txt = resp.text().await.unwrap_or_default();
            return Err(OllamaError::ApiError(code, txt));
        }
        Ok(())
    }

    /// Best-effort immediate VRAM unload of a model (`keep_alive: 0`) so an 8 GB GPU avoids heavy-model contention.
    pub async fn unload_model(&self, model: &str) -> Result<(), OllamaError> {
        let payload = json!({
            "model": model,
            "messages": [],
            "keep_alive": 0,
        });
        let timeout_ms = if is_loopback_base_url(&self.base_url) {
            500
        } else {
            1500
        };
        let resp = self
            .http
            .post(format!("{}/api/chat", self.base_url))
            .timeout(Duration::from_millis(timeout_ms))
            .json(&payload)
            .send()
            .await
            .map_err(|e| OllamaError::Unreachable(e.to_string()))?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let txt = resp.text().await.unwrap_or_default();
            return Err(OllamaError::ApiError(code, txt));
        }
        Ok(())
    }

    /// Stream NDJSON `/api/chat` chunks incrementally to `tx` while accumulating final response & tool calls.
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
            "keep_alive": DEFAULT_CHAT_KEEP_ALIVE,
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
        let mut buf = Vec::<u8>::with_capacity(4096);
        let mut full_content = String::with_capacity(512);
        let mut tool_calls = Vec::new();

        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res?;
            buf.extend_from_slice(&chunk);
            // Parse complete `\n`-delimited NDJSON lines accumulated across arbitrary TCP byte chunks.
            let mut cursor = 0usize;
            while let Some(rel_pos) = buf[cursor..].iter().position(|&b| b == b'\n') {
                let end_pos = cursor + rel_pos;
                let line_slice = &buf[cursor..end_pos];
                cursor = end_pos + 1;
                let parsed = match std::str::from_utf8(line_slice) {
                    Ok(s) => {
                        let trimmed = s.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        serde_json::from_str::<StreamNdjsonChunk>(trimmed)
                    }
                    Err(_) => {
                        let lossy = String::from_utf8_lossy(line_slice);
                        let trimmed = lossy.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        serde_json::from_str::<StreamNdjsonChunk>(trimmed)
                    }
                };
                if let Ok(obj) = parsed {
                    let token = if let Some(msg) = obj.message {
                        if !msg.content.is_empty() {
                            if ttft_ms.is_none() {
                                ttft_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
                            }
                            full_content.push_str(&msg.content);
                        }
                        if !msg.tool_calls.is_empty() {
                            tool_calls.extend(msg.tool_calls);
                        }
                        msg.content
                    } else {
                        String::new()
                    };
                    let done = obj.done;
                    let _ = tx
                        .send(StreamChunk {
                            token,
                            done,
                            tool_calls: if done { tool_calls.clone() } else { Vec::new() },
                        })
                        .await;
                }
            }
            if cursor > 0 {
                buf.drain(..cursor);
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
                    // Fail fast on 4xx/OOM/missing-model errors rather than wasting retry backoff.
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
                    let is_connect = e.is_connect();
                    last_err = OllamaError::Unreachable(e.to_string());
                    // Connection refused on local loopback will not heal via millisecond retry backoff.
                    if is_connect
                        && (self.base_url.contains("127.0.0.1")
                            || self.base_url.contains("localhost"))
                    {
                        return Err(last_err);
                    }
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

    #[tokio::test]
    async fn embed_serves_cached_vectors_without_network() {
        let client = OllamaClient::new("http://127.0.0.1:9");
        assert!(client.embed("nomic", &[]).await.unwrap().is_empty());

        let text = "cached embedding test".to_string();
        let hash: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        let key = EmbedCacheKey {
            model: "nomic".to_string(),
            revision: String::new(),
            api_version: EMBED_API_VERSION,
            normalize: false,
            text_hash: hash,
        };
        client.embed_cache.lock().lru.put(key, vec![0.25, 0.75]);

        let out = client.embed("nomic", &[text.clone(), text]).await.unwrap();
        assert_eq!(out, vec![vec![0.25, 0.75], vec![0.25, 0.75]]);
        assert_eq!(client.embed_cache_stats().hits, 2);

        // Model revision switch invalidates reuse cleanly without returning stale vector.
        client.set_model_revision("nomic", "sha256:new_rev");
        assert!(client
            .embed("nomic", &["uncached".to_string()])
            .await
            .is_err());
    }

    #[test]
    fn deserializes_null_content_and_tool_calls_in_chat_message() {
        let json_str = r#"{"role":"assistant","content":null,"tool_calls":null}"#;
        let msg: ChatMessage = serde_json::from_str(json_str).unwrap();
        assert_eq!(msg.role, "assistant");
        assert!(msg.content.is_empty());
        assert!(msg.tool_calls.is_empty());
    }
}
