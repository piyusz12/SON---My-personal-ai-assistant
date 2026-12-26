//! Local LLM inference, embedding cache, NVML GPU telemetry, and VRAM model residency management.
//!
//! Role in SON architecture:
//! - Abstracts all local Ollama HTTP interactions (`OllamaClient`), NVIDIA NVML VRAM/GPU
//!   budgeting (`GpuManager`), and single-heavy-model residency scheduling
//!   (`ModelResourceManager`) coordinated with `AdaptiveResourceGovernor` (`son-runtime`).
//! - Never silently falls back to cloud APIs; local faults are classified via
//!   `son-telemetry::OperationErrorClass` for circuit-breaker and health reporting.
//!
//! Crucial invariants:
//! - Hardware VRAM and compute ceilings are hard-capped at 95% (`MAX_VRAM_PERCENT`,
//!   `MAX_COMPUTE_PERCENT`) for RTX 4060 8GB safety.
//! - Concurrent identical model loads and identical embedding misses are coalesced
//!   to prevent duplicate Ollama work (anti-stampede).

pub mod gpu;
pub mod ollama;
pub mod resource_manager;

pub use gpu::{GpuError, GpuManager, GpuMetricsSnapshot, MAX_COMPUTE_PERCENT, MAX_VRAM_PERCENT};
pub use ollama::{
    ChatMessage, ChatRequest, ChatResponse, EmbedCacheStats, ModelMetadata, OllamaClient,
    OllamaError, OllamaToolCall, RejectedModel, StreamChunk, VisionProbeResult,
};
pub use resource_manager::{
    classify_ollama_error, model_tag_matches, ModelInferenceGuard, ModelResourceManager,
    ModelResourceSnapshot, ModelTaskKind, OllamaCapabilitySnapshot, ResidentModelRecord,
};
