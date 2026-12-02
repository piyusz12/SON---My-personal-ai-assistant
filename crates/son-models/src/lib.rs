pub mod gpu;
pub mod ollama;

pub use gpu::{GpuError, GpuManager, GpuMetricsSnapshot, MAX_COMPUTE_PERCENT, MAX_VRAM_PERCENT};
pub use ollama::{
    ChatMessage, ChatRequest, ChatResponse, ModelMetadata, OllamaClient, OllamaError,
    OllamaToolCall, RejectedModel, StreamChunk, VisionProbeResult,
};
