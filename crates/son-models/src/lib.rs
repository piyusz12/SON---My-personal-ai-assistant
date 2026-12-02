pub mod gpu;
pub mod ollama;
pub mod resource_manager;

pub use gpu::{GpuError, GpuManager, GpuMetricsSnapshot, MAX_COMPUTE_PERCENT, MAX_VRAM_PERCENT};
pub use ollama::{
    ChatMessage, ChatRequest, ChatResponse, EmbedCacheStats, ModelMetadata, OllamaClient,
    OllamaError, OllamaToolCall, RejectedModel, StreamChunk, VisionProbeResult,
};
pub use resource_manager::{
    classify_ollama_error, ModelInferenceGuard, ModelResourceManager, ModelResourceSnapshot,
    ModelTaskKind, OllamaCapabilitySnapshot, ResidentModelRecord,
};
