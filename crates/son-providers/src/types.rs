//! Core data types, capability negotiation contracts, and privacy preview structures for `son-providers`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Supported local and cloud AI inference backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Ollama,
    #[serde(rename = "openai_compatible_local", alias = "open_ai_compatible_local")]
    OpenAiCompatibleLocal,
    #[serde(rename = "openai", alias = "open_ai")]
    OpenAi,
    Anthropic,
    Gemini,
    #[serde(
        rename = "generic_openai_compatible",
        alias = "generic_open_ai_compatible"
    )]
    GenericOpenAiCompatible,
}

impl ProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::OpenAiCompatibleLocal => "openai_compatible_local",
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::GenericOpenAiCompatible => "generic_openai_compatible",
        }
    }

    pub fn is_inherently_local(self) -> bool {
        matches!(self, Self::Ollama | Self::OpenAiCompatibleLocal)
    }

    pub fn default_base_url(self) -> Option<&'static str> {
        match self {
            Self::Ollama => Some("http://localhost:11434"),
            Self::OpenAiCompatibleLocal => Some("http://127.0.0.1:1234/v1"),
            Self::OpenAi => Some("https://api.openai.com/v1"),
            Self::Anthropic => Some("https://api.anthropic.com/v1"),
            Self::Gemini => Some("https://generativelanguage.googleapis.com/v1beta"),
            Self::GenericOpenAiCompatible => None,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "ollama" => Some(Self::Ollama),
            "openai_compatible_local" | "local_openai" | "lmstudio" => {
                Some(Self::OpenAiCompatibleLocal)
            }
            "openai" => Some(Self::OpenAi),
            "anthropic" | "claude" => Some(Self::Anthropic),
            "gemini" | "google" | "google_gemini" => Some(Self::Gemini),
            "generic_openai_compatible" | "openai_compatible" | "custom" => {
                Some(Self::GenericOpenAiCompatible)
            }
            _ => None,
        }
    }
}

/// Logical inference task categories enabling per-task model/provider routing (`Phase 3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskRole {
    DefaultChat,
    Coding,
    Planning,
    Vision,
    Embedding,
    Summarization,
    FastResponse,
}

impl TaskRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DefaultChat => "default_chat",
            Self::Coding => "coding",
            Self::Planning => "planning",
            Self::Vision => "vision",
            Self::Embedding => "embedding",
            Self::Summarization => "summarization",
            Self::FastResponse => "fast_response",
        }
    }
}

/// Capabilities explicitly negotiated by a provider or discovered model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ModelCapabilities {
    pub supports_chat: bool,
    pub supports_tools: bool,
    pub supports_structured_json: bool,
    pub supports_streaming: bool,
    pub supports_vision: bool,
    pub supports_embeddings: bool,
    pub supports_audio: bool,
    pub context_window: Option<u32>,
}

/// Discovered or configured model descriptor with honest capability & optional verified pricing metadata.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProviderModelInfo {
    pub id: String,
    pub display_name: String,
    pub provider_id: String,
    pub capabilities: ModelCapabilities,
    pub pricing_per_1m_input_usd: Option<f64>,
    pub pricing_per_1m_output_usd: Option<f64>,
    pub pricing_updated_at: Option<String>,
}

/// Non-secret persisted configuration for one AI provider belonging to a user profile.
/// API keys are NEVER stored here; they live exclusively in `DpapiSecretVault`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProviderConfig {
    pub provider_id: String,
    pub kind: ProviderKind,
    pub display_name: String,
    pub base_url: Option<String>,
    pub enabled: bool,
    pub is_primary: bool,
    pub priority: u32,
    pub default_model: String,
    pub task_models: BTreeMap<TaskRole, String>,
    pub fallback_provider_id: Option<String>,
    pub allow_explicit_fallback: bool,
    pub daily_budget_usd: Option<f64>,
    pub monthly_budget_usd: Option<f64>,
    pub session_budget_usd: Option<f64>,
    pub daily_token_limit: Option<u64>,
    pub per_request_max_tokens: Option<u32>,
    pub max_retries: u32,
    pub timeout_secs: u64,
}

/// Maps legacy V4.x/early-V5 default model names to the current SON local model stack
/// while leaving any user-customized model selection unchanged.
pub fn migrate_legacy_ollama_model_name(model: &str) -> String {
    let trimmed = model.trim();
    if trimmed.eq_ignore_ascii_case("llama3.2:latest") || trimmed.eq_ignore_ascii_case("llama3.2") {
        "qwen3.5:4b".to_string()
    } else if trimmed.eq_ignore_ascii_case("qwen2.5-coder:7b")
        || trimmed.eq_ignore_ascii_case("qwen2.5-coder")
    {
        "mimo-v2.6".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Default per-task Ollama model routing for the SON local 5-model architecture.
pub fn default_ollama_task_models() -> BTreeMap<TaskRole, String> {
    let mut map = BTreeMap::new();
    map.insert(TaskRole::DefaultChat, "qwen3.5:4b".to_string());
    map.insert(TaskRole::Coding, "mimo-v2.6".to_string());
    map.insert(TaskRole::Planning, "Qwen3:8b".to_string());
    map.insert(TaskRole::Vision, "qwen3-vl:8b".to_string());
    map.insert(TaskRole::Embedding, "nomic-embed-text:latest".to_string());
    map.insert(TaskRole::Summarization, "qwen3.5:4b".to_string());
    map.insert(TaskRole::FastResponse, "qwen3.5:4b".to_string());
    map
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            provider_id: "ollama_local".to_string(),
            kind: ProviderKind::Ollama,
            display_name: "Ollama (Local)".to_string(),
            base_url: Some("http://localhost:11434".to_string()),
            enabled: true,
            is_primary: true,
            priority: 1,
            default_model: "qwen3.5:4b".to_string(),
            task_models: BTreeMap::new(),
            fallback_provider_id: None,
            allow_explicit_fallback: false,
            daily_budget_usd: None,
            monthly_budget_usd: None,
            session_budget_usd: None,
            daily_token_limit: None,
            per_request_max_tokens: None,
            max_retries: 1,
            timeout_secs: 90,
        }
    }
}

/// Unified message structure across Ollama, OpenAI, Anthropic, and Gemini adapters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedChatMessage {
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub images_base64: Vec<String>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub tool_calls: Vec<UnifiedToolCall>,
}

/// Normalized function/tool invocation requested by an LLM.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

/// Unified inference request passed into `AIProvider::generate` / `ProviderRouter`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedChatRequest {
    pub task_role: TaskRole,
    pub model: String,
    pub messages: Vec<UnifiedChatMessage>,
    #[serde(default)]
    pub tools: Vec<Value>,
    #[serde(default)]
    pub structured_schema: Option<Value>,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub has_file_attachments: bool,
    #[serde(default)]
    pub has_image_attachments: bool,
    #[serde(default)]
    pub uses_profile_memory: bool,
    #[serde(default)]
    pub cloud_confirmed: bool,
}

/// Token accounting metadata reported by providers; missing counts are never fabricated.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub usage_available: bool,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
}

/// Response returned by an `AIProvider` and annotated by `ProviderRouter` with actual routing facts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedChatResponse {
    pub provider_id: String,
    pub provider_kind: ProviderKind,
    pub model: String,
    pub is_local: bool,
    pub fallback_used: bool,
    pub content: String,
    pub tool_calls: Vec<UnifiedToolCall>,
    pub usage: TokenUsage,
    pub estimated_cost_usd: Option<f64>,
    pub pricing_updated_at: Option<String>,
    pub duration_ms: f64,
    pub privacy_preview: Option<CloudPrivacyPreview>,
}

/// Incremental streaming chunk emitted by `AIProvider::stream`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamDelta {
    pub text: String,
    pub done: bool,
}

/// Normalized structured streaming event emitted incrementally by `AIProvider::stream_events` (`SON V5.1`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StreamEvent {
    Start {
        provider_id: String,
        model: String,
    },
    TextDelta {
        text: String,
    },
    ToolCallStart {
        index: usize,
        id: String,
        name: String,
    },
    ToolCallDelta {
        index: usize,
        id: String,
        arguments_delta: String,
    },
    ToolCallComplete {
        index: usize,
        id: String,
        name: String,
        arguments: Value,
    },
    Usage {
        usage: TokenUsage,
    },
    FinishReason {
        reason: String,
    },
    Error {
        message: String,
        retryable: bool,
    },
    Done {
        full_text: String,
        duration_ms: f64,
    },
}

/// Result of probing a configured AI provider's reachability and credentials.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderHealthReport {
    pub provider_id: String,
    pub kind: ProviderKind,
    pub is_local: bool,
    pub healthy: bool,
    pub reachable: bool,
    pub credentials_present: bool,
    pub models_discovered: usize,
    pub latency_ms: f64,
    pub message: String,
}

/// Explicit summary shown to users before transmitting data to a cloud AI provider (`Phase 5`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudPrivacyPreview {
    pub requires_confirmation: bool,
    pub target_provider_id: String,
    pub target_provider_name: String,
    pub target_model: String,
    pub is_local: bool,
    pub will_send_conversation: bool,
    pub will_send_memory: bool,
    pub will_send_files: bool,
    pub will_send_images: bool,
    pub redaction_applied: bool,
    pub summary: String,
}
