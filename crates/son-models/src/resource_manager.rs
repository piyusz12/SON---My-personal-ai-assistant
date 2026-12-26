//! Model selection, VRAM residency discipline, and anti-stampede inference gating.
//!
//! Role in SON architecture:
//! - Sits between `SonOrchestrator` (`son-core`) and `OllamaClient` + `GpuManager` to
//!   coordinate which local model runs for each task (`ModelTaskKind`), adapt context
//!   windows/embedding batch sizes to `AdaptiveResourceGovernor` (`son-runtime`), and
//!   prevent multiple heavy models from thrashing the RTX 4060's 8 GB VRAM.
//!
//! Crucial invariants:
//! - Concurrent loads of the same unloaded model coalesce via `inflight_loads` (`watch` channel)
//!   so only one leader probes/loads metadata while followers await the result.
//! - Heavy non-embedding models follow single-heavy-model residency: loading a second heavy
//!   model evicts prior non-embedding reservations in `GpuManager`.
//! - `ModelInferenceGuard` owns a Tokio `OwnedSemaphorePermit` and decrements the governor's
//!   `active_inference` gauge on drop even if a task returns early or panics.

use crate::gpu::{GpuManager, GpuMetricsSnapshot};
use crate::ollama::{OllamaClient, OllamaError};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use son_config::{ModelsConfig, RuntimeMode};
use son_runtime::{AdaptiveResourceGovernor, EffectiveRuntimeLimits, ResourcePressureState};
use son_telemetry::OperationErrorClass;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, Semaphore};

/// Classify Ollama errors conservatively for circuit breaker and retry gating (never silent cloud fallback).
pub fn classify_ollama_error(err: &OllamaError) -> OperationErrorClass {
    match err {
        OllamaError::Unreachable(msg) => {
            let low = msg.to_ascii_lowercase();
            if low.contains("timeout") || low.contains("refused") || low.contains("error sending") {
                OperationErrorClass::Transient
            } else {
                OperationErrorClass::MissingDependency
            }
        }
        OllamaError::ApiError(code, msg) => {
            let low = msg.to_ascii_lowercase();
            if *code == 404 || low.contains("not found") || low.contains("pull") {
                OperationErrorClass::MissingDependency
            } else if low.contains("out of memory") || low.contains("vram") || *code == 503 {
                OperationErrorClass::ResourceExhaustion
            } else if *code == 401 || *code == 403 {
                OperationErrorClass::Authentication
            } else if *code >= 500 {
                OperationErrorClass::Transient
            } else {
                OperationErrorClass::Permanent
            }
        }
        OllamaError::Http(req_err) => {
            if req_err.is_timeout() || req_err.is_connect() {
                OperationErrorClass::Transient
            } else {
                OperationErrorClass::Permanent
            }
        }
    }
}

/// Point-in-time reachability and configured-model availability probe result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaCapabilitySnapshot {
    pub liveness_reachable: bool,
    pub main_model_ready: bool,
    #[serde(default)]
    pub coding_model_ready: bool,
    #[serde(default)]
    pub planner_model_ready: bool,
    pub vision_model_ready: bool,
    pub embed_model_ready: bool,
    pub installed_models: Vec<String>,
    pub diagnostic: Option<String>,
}

/// Compare an installed Ollama tag (`"mimo-v2.6:latest"`) with a configured model name (`"mimo-v2.6"`),
/// handling case differences and optional implicit `:latest` suffix without fabricating entries.
pub fn model_tag_matches(installed: &str, requested: &str) -> bool {
    let inst = installed.trim();
    let req = requested.trim();
    if inst.is_empty() || req.is_empty() {
        return false;
    }
    if inst.eq_ignore_ascii_case(req) {
        return true;
    }
    if !req.contains(':') && inst.eq_ignore_ascii_case(&format!("{req}:latest")) {
        return true;
    }
    if !inst.contains(':') && req.eq_ignore_ascii_case(&format!("{inst}:latest")) {
        return true;
    }
    false
}

/// Workload classification used to route models and size context windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelTaskKind {
    Conversation,
    Coding,
    StructuredPlanning,
    Vision,
    Embedding,
    Speech,
}

/// Accounting record for a model currently tracked as resident in local VRAM.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResidentModelRecord {
    pub model: String,
    pub task_kind: ModelTaskKind,
    pub estimated_vram_mb: u64,
    pub last_load_duration_ms: f64,
    pub use_count: u64,
    pub last_used_epoch_ms: u64,
}

/// Aggregate model residency, coalescing, and GPU telemetry snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelResourceSnapshot {
    pub active_models: Vec<ResidentModelRecord>,
    pub resident_count: usize,
    pub switch_count: u64,
    pub coalesced_loads: u64,
    pub rejected_pressure_loads: u64,
    pub gpu: GpuMetricsSnapshot,
}

type LoadSender = watch::Sender<Option<Result<f64, String>>>;

/// Intelligent Ollama model & RTX 4060 8 GB VRAM coordinator.
/// Reuses `OllamaClient`, `GpuManager`, and `AdaptiveResourceGovernor` without creating a second router.
pub struct ModelResourceManager {
    ollama: Arc<OllamaClient>,
    gpu: Arc<GpuManager>,
    governor: Arc<AdaptiveResourceGovernor>,
    inference_gate: Arc<Semaphore>,
    resident: Mutex<HashMap<String, ResidentModelRecord>>,
    last_primary_model: Mutex<Option<String>>,
    inflight_loads: Mutex<HashMap<String, Arc<LoadSender>>>,
    switch_count: AtomicU64,
    coalesced_loads: AtomicU64,
    rejected_pressure_loads: AtomicU64,
}

impl std::fmt::Debug for ModelResourceManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelResourceManager")
            .field("resident_count", &self.resident.lock().len())
            .field("switch_count", &self.switch_count.load(Ordering::Relaxed))
            .finish()
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Conservative estimated VRAM footprint for single-8GB-GPU laptop scheduling when live metadata unavailable.
fn estimate_model_vram_mb(model: &str, task: ModelTaskKind) -> u64 {
    let lower = model.to_ascii_lowercase();
    if task == ModelTaskKind::Embedding || lower.contains("embed") {
        450
    } else if task == ModelTaskKind::Vision || lower.contains("-vl") || lower.contains("vision") {
        6_300
    } else if lower.contains("3b") || lower.contains("3.2:latest") {
        2_600
    } else if lower.contains("4b") || lower.contains("qwen3.5:4b") {
        3_200
    } else if lower.contains("mimo") || lower.contains("qwen3:8b") || lower.contains("8b") || lower.contains("9b") {
        5_600
    } else {
        5_200
    }
}

impl ModelResourceManager {
    pub fn new(
        ollama: Arc<OllamaClient>,
        gpu: Arc<GpuManager>,
        governor: Arc<AdaptiveResourceGovernor>,
        max_concurrent_inference: usize,
    ) -> Self {
        Self {
            ollama,
            gpu,
            governor,
            inference_gate: Arc::new(Semaphore::new(max_concurrent_inference.clamp(1, 4))),
            resident: Mutex::new(HashMap::new()),
            last_primary_model: Mutex::new(None),
            inflight_loads: Mutex::new(HashMap::new()),
            switch_count: AtomicU64::new(0),
            coalesced_loads: AtomicU64::new(0),
            rejected_pressure_loads: AtomicU64::new(0),
        }
    }

    /// Choose the target model for `task`, honoring explicit overrides or reusing the active primary model.
    pub fn select_model_for_task(
        &self,
        cfg: &ModelsConfig,
        override_model: Option<&str>,
        task: ModelTaskKind,
    ) -> String {
        if let Some(ov) = override_model.map(str::trim).filter(|s| !s.is_empty()) {
            return ov.to_string();
        }
        match task {
            ModelTaskKind::Coding => cfg.coding_model.clone(),
            ModelTaskKind::StructuredPlanning => cfg.planner_model.clone(),
            ModelTaskKind::Vision => cfg.vision_model.clone(),
            ModelTaskKind::Embedding => cfg.embed_model.clone(),
            ModelTaskKind::Conversation | ModelTaskKind::Speech => {
                // Reuse compatible resident primary model if already loaded to avoid churn.
                if let Some(last) = self.last_primary_model.lock().as_ref() {
                    if last == &cfg.main_model {
                        return last.clone();
                    }
                }
                cfg.main_model.clone()
            }
        }
    }

    /// Clamp `num_ctx` by task type and throttle down to `<= 2048` under High/Critical pressure or BatterySaver.
    pub fn select_context_window(
        &self,
        task: ModelTaskKind,
        configured_ctx: usize,
        limits: &EffectiveRuntimeLimits,
    ) -> usize {
        let base = configured_ctx.clamp(512, 8192);
        let constrained = limits.pressure_state >= ResourcePressureState::High
            || limits.effective_mode == RuntimeMode::BatterySaver;
        match task {
            ModelTaskKind::Vision => 2048,
            ModelTaskKind::StructuredPlanning => {
                if constrained {
                    base.min(2048)
                } else {
                    base.clamp(2048, 4096)
                }
            }
            ModelTaskKind::Coding | ModelTaskKind::Conversation => {
                if constrained {
                    base.min(2048)
                } else {
                    base.min(4096)
                }
            }
            ModelTaskKind::Embedding | ModelTaskKind::Speech => 1024,
        }
    }

    pub fn adaptive_embed_batch_size(&self, limits: &EffectiveRuntimeLimits) -> usize {
        limits.max_embedding_batch_size.clamp(1, 64)
    }

    /// Coordinate concurrent model loads (anti-stampede), enforce VRAM ceiling & pressure gates,
    /// and return a guard holding a bounded inference concurrency permit.
    pub async fn begin_inference(
        &self,
        model: &str,
        task: ModelTaskKind,
        nonessential: bool,
    ) -> Result<ModelInferenceGuard<'_>, OllamaError> {
        let limits = self.governor.evaluate_current();
        let already_resident = self.resident.lock().contains_key(model);

        // Gate non-essential cold loads when governor disallows expensive model loads.
        if !already_resident && nonessential && !limits.allow_new_expensive_model_loads {
            self.rejected_pressure_loads.fetch_add(1, Ordering::Relaxed);
            return Err(OllamaError::ApiError(
                503,
                format!(
                    "Deferred loading non-essential model '{model}' due to {} resource pressure",
                    limits.pressure_state.as_str()
                ),
            ));
        }

        let est_mb = estimate_model_vram_mb(model, task);
        // Single-heavy-model discipline on 8 GB RTX 4060: collect & release stale heavy models BEFORE
        // loading the new model so Ollama clears VRAM cleanly instead of triggering OOM/CPU spill.
        let mut stale_to_unload = Vec::new();
        if !already_resident && task != ModelTaskKind::Embedding {
            let mut res = self.resident.lock();
            let stale_keys: Vec<String> = res
                .iter()
                .filter(|(k, v)| k.as_str() != model && v.task_kind != ModelTaskKind::Embedding)
                .map(|(k, _)| k.clone())
                .collect();
            for k in stale_keys {
                res.remove(&k);
                self.gpu.release(&format!("model:{k}"));
                stale_to_unload.push(k);
            }
        }
        for stale in &stale_to_unload {
            let _ = self.ollama.unload_model(stale).await;
        }

        // Anti-stampede coordination when multiple concurrent tasks request the same unloaded model
        if !already_resident {
            self.coordinate_model_load(model, task).await;
        } else if let Some(rec) = self.resident.lock().get_mut(model) {
            rec.use_count += 1;
            rec.last_used_epoch_ms = now_epoch_ms();
        }

        // Best-effort VRAM reservation: reject non-essential or high-pressure callers if 95% ceiling would be exceeded.
        if let Err(e) = self.gpu.reserve(&format!("model:{model}"), est_mb) {
            if nonessential || limits.pressure_state >= ResourcePressureState::High {
                return Err(OllamaError::ApiError(503, e.to_string()));
            }
        }

        // Acquire bounded inference semaphore permit before updating active inference gauges.
        let permit = self
            .inference_gate
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| OllamaError::ApiError(503, "Inference gate closed".to_string()))?;

        if task != ModelTaskKind::Embedding {
            let mut last = self.last_primary_model.lock();
            if last.as_deref() != Some(model) {
                if last.is_some() {
                    self.switch_count.fetch_add(1, Ordering::Relaxed);
                }
                *last = Some(model.to_string());
            }
        }

        let prev_inf = self
            .governor
            .latest_sample()
            .active_inference
            .saturating_add(1);
        self.governor.set_active_inference(prev_inf);
        self.governor
            .set_active_model_residency(self.resident.lock().len());

        Ok(ModelInferenceGuard {
            mgr: self,
            _permit: permit,
        })
    }

    // Singleflight model load coordinator: first caller becomes leader, concurrent callers subscribe to `watch`.
    async fn coordinate_model_load(&self, model: &str, task: ModelTaskKind) {
        let (is_leader, sender, mut follower_rx) = {
            let mut inflight = self.inflight_loads.lock();
            if let Some(existing) = inflight.get(model) {
                self.coalesced_loads.fetch_add(1, Ordering::Relaxed);
                (false, Arc::clone(existing), Some(existing.subscribe()))
            } else {
                let (tx, _rx) = watch::channel(None);
                let tx_arc = Arc::new(tx);
                inflight.insert(model.to_string(), Arc::clone(&tx_arc));
                (true, tx_arc, None)
            }
        };

        if !is_leader {
            if let Some(ref mut rx) = follower_rx {
                loop {
                    if rx.borrow().is_some() {
                        break;
                    }
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            }
            return;
        }

        let t0 = Instant::now();
        let rev_res = self.ollama.show_model(model).await;
        let load_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let est_vram = estimate_model_vram_mb(model, task);

        if let Ok(ref meta) = rev_res {
            self.ollama.set_model_revision(
                model,
                format!("{}:{}", meta.architecture, meta.context_length),
            );
        }

        {
            let mut res = self.resident.lock();
            res.insert(
                model.to_string(),
                ResidentModelRecord {
                    model: model.to_string(),
                    task_kind: task,
                    estimated_vram_mb: est_vram,
                    last_load_duration_ms: load_ms,
                    use_count: 1,
                    last_used_epoch_ms: now_epoch_ms(),
                },
            );
        }
        self.inflight_loads.lock().remove(model);
        let _ = sender.send(Some(Ok(load_ms)));
    }

    /// Chunked embedding helper automatically adapting batch size to governor limits.
    pub async fn embed_adaptive(
        &self,
        model: &str,
        inputs: &[String],
    ) -> Result<Vec<Vec<f32>>, OllamaError> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let limits = self.governor.evaluate_current();
        let batch_sz = self.adaptive_embed_batch_size(&limits);
        let mut all = Vec::with_capacity(inputs.len());
        for chunk in inputs.chunks(batch_sz) {
            let mut part = self.ollama.embed(model, chunk).await?;
            all.append(&mut part);
        }
        Ok(all)
    }

    pub fn snapshot(&self) -> ModelResourceSnapshot {
        let mut models: Vec<ResidentModelRecord> = self.resident.lock().values().cloned().collect();
        models.sort_by_key(|a| std::cmp::Reverse(a.last_used_epoch_ms));
        ModelResourceSnapshot {
            resident_count: models.len(),
            active_models: models,
            switch_count: self.switch_count.load(Ordering::Relaxed),
            coalesced_loads: self.coalesced_loads.load(Ordering::Relaxed),
            rejected_pressure_loads: self.rejected_pressure_loads.load(Ordering::Relaxed),
            gpu: self.gpu.snapshot(),
        }
    }

    /// Bounded health & capability probe separating Ollama host reachability from configured model availability.
    pub async fn probe_capability(&self, cfg: &ModelsConfig) -> OllamaCapabilitySnapshot {
        match self.ollama.list_models_cached().await {
            Ok(names) => {
                let has = |target: &str| names.iter().any(|n| model_tag_matches(n, target));
                let main_ready = has(&cfg.main_model);
                let coding_ready = has(&cfg.coding_model);
                let planner_ready = has(&cfg.planner_model);
                let vision_ready = has(&cfg.vision_model);
                let embed_ready = has(&cfg.embed_model);
                let diagnostic = if !main_ready {
                    Some(format!(
                        "Configured main model '{}' missing in Ollama",
                        cfg.main_model
                    ))
                } else if !coding_ready {
                    Some(format!(
                        "Configured coding model '{}' missing in Ollama",
                        cfg.coding_model
                    ))
                } else if !planner_ready {
                    Some(format!(
                        "Configured planner model '{}' missing in Ollama",
                        cfg.planner_model
                    ))
                } else if !vision_ready {
                    Some(format!(
                        "Configured vision model '{}' missing in Ollama",
                        cfg.vision_model
                    ))
                } else if !embed_ready {
                    Some(format!(
                        "Configured embedding model '{}' missing in Ollama",
                        cfg.embed_model
                    ))
                } else {
                    None
                };
                OllamaCapabilitySnapshot {
                    liveness_reachable: true,
                    main_model_ready: main_ready,
                    coding_model_ready: coding_ready,
                    planner_model_ready: planner_ready,
                    vision_model_ready: vision_ready,
                    embed_model_ready: embed_ready,
                    installed_models: names,
                    diagnostic,
                }
            }
            Err(e) => OllamaCapabilitySnapshot {
                liveness_reachable: false,
                main_model_ready: false,
                coding_model_ready: false,
                planner_model_ready: false,
                vision_model_ready: false,
                embed_model_ready: false,
                installed_models: Vec::new(),
                diagnostic: Some(e.to_string()),
            },
        }
    }
}

/// RAII guard holding an inference concurrency permit and decrementing `active_inference` on drop.
pub struct ModelInferenceGuard<'a> {
    mgr: &'a ModelResourceManager,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl std::fmt::Debug for ModelInferenceGuard<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelInferenceGuard").finish()
    }
}

impl Drop for ModelInferenceGuard<'_> {
    fn drop(&mut self) {
        let cur = self.mgr.governor.latest_sample().active_inference;
        self.mgr
            .governor
            .set_active_inference(cur.saturating_sub(1));
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use son_config::PerformancePolicyConfig;
    use son_runtime::ResourceTelemetrySample;

    #[tokio::test]
    async fn coalesces_concurrent_model_loads_and_adapts_batches_under_pressure() {
        let ollama = Arc::new(OllamaClient::new("http://127.0.0.1:9"));
        let gpu = Arc::new(GpuManager::new());
        let governor = Arc::new(AdaptiveResourceGovernor::new(
            PerformancePolicyConfig::default(),
        ));
        let mgr = Arc::new(ModelResourceManager::new(
            Arc::clone(&ollama),
            gpu,
            Arc::clone(&governor),
            1,
        ));

        // 4 concurrent calls requesting the same unloaded model coalesce load coordination
        let mut tasks = Vec::new();
        for _ in 0..4 {
            let m = Arc::clone(&mgr);
            tasks.push(tokio::spawn(async move {
                m.coordinate_model_load("qwen3.5:4b", ModelTaskKind::Conversation)
                    .await;
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
        assert_eq!(mgr.snapshot().coalesced_loads, 3);

        let cfg = ModelsConfig::default();
        assert_eq!(
            mgr.select_model_for_task(&cfg, None, ModelTaskKind::Conversation),
            "qwen3.5:4b"
        );
        assert_eq!(
            mgr.select_model_for_task(&cfg, None, ModelTaskKind::Coding),
            "mimo-v2.6"
        );
        assert_eq!(
            mgr.select_model_for_task(&cfg, None, ModelTaskKind::StructuredPlanning),
            "Qwen3:8b"
        );
        assert_eq!(
            mgr.select_model_for_task(&cfg, None, ModelTaskKind::Vision),
            "qwen3-vl:8b"
        );
        assert_eq!(
            mgr.select_model_for_task(&cfg, None, ModelTaskKind::Embedding),
            "nomic-embed-text:latest"
        );
        assert!(model_tag_matches("mimo-v2.6:latest", "mimo-v2.6"));
        assert_eq!(estimate_model_vram_mb("qwen3.5:4b", ModelTaskKind::Conversation), 3_200);
        assert_eq!(estimate_model_vram_mb("mimo-v2.6", ModelTaskKind::Coding), 5_600);

        // Under Critical pressure, non-essential new heavy loads are refused safely
        governor.update_telemetry(ResourceTelemetrySample {
            cpu_percent: 98.0,
            ram_used_bytes: 15 * 1024 * 1024 * 1024,
            ram_total_bytes: 16 * 1024 * 1024 * 1024,
            on_ac_power: true,
            ..Default::default()
        });
        let err = mgr
            .begin_inference("other-heavy:8b", ModelTaskKind::Coding, true)
            .await;
        assert!(err.is_err());
        assert_eq!(mgr.snapshot().rejected_pressure_loads, 1);
    }
}
