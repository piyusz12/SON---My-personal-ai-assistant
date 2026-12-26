//! Strongly typed configuration loader and validator for SON V3.
//!
//! Preserves exact backward compatibility with `core/config.py`, `data/app_settings.json`,
//! and `SON_*` / `OLLAMA_HOST` environment variable overrides while keeping plaintext
//! secrets out of configuration files.
//!
//! Role in SON architecture:
//! - Single source of truth for workspace paths, model identifiers, GPU/VRAM ceilings,
//!   voice/vision toggles, IPC endpoints, and adaptive performance policy thresholds.
//! - Consumed by `son-backend`, `son-runtime`, `son-models`, `son-core`, and `son-ipc`.
//!
//! Load precedence (lowest to highest):
//! 1. Built-in defaults (`Default` impls tuned for Ryzen 7 7840HS + RTX 4060 8GB + 16GB RAM)
//! 2. `config/son.toml` (if present; scanned for forbidden plaintext secrets first)
//! 3. `data/app_settings.json` (shared settings written by the C# WPF desktop frontend)
//! 4. Process environment variables (`OLLAMA_HOST`, `SON_MAIN_MODEL`, `SON_RUNTIME_MODE`, etc.)
//!
//! Crucial invariants:
//! - Plaintext secret keys (`api_key`, `password`, etc.) anywhere outside `[secret_refs]`
//!   are rejected with `ConfigError::PlaintextSecretForbidden`.
//! - Hardware ceilings (`max_util_percent`, `max_vram_percent`) cannot exceed 95.0%.
//! - Network bindings (`ws_host`, `ipc_pipe_name`) are restricted to loopback / local pipe.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Configuration validation and loading errors.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("I/O error reading configuration file '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Failed to parse TOML configuration in '{path}': {source}")]
    TomlParse {
        path: PathBuf,
        #[source]
        source: Box<toml::de::Error>,
    },

    #[error("Invalid configuration value for '{field}': {message}")]
    Validation {
        field: &'static str,
        message: String,
    },

    #[error("Security violation: plaintext secret key '{key}' is forbidden inside config files; use environment variable references instead")]
    PlaintextSecretForbidden { key: String },
}

/// Legacy permission level classification mapped onto SON V3 Risk Tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecurityLevel {
    Safe,
    Medium,
    Sensitive,
    Critical,
}

/// Adaptive runtime operating profile balancing responsiveness, battery, and resource headroom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeMode {
    #[default]
    Auto,
    Balanced,
    Performance,
    BatterySaver,
}

impl RuntimeMode {
    /// Parse a user/config string into `RuntimeMode`, tolerating hyphens and casing.
    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "auto" => Some(Self::Auto),
            "balanced" => Some(Self::Balanced),
            "performance" => Some(Self::Performance),
            "battery_saver" | "batterysaver" | "battery" => Some(Self::BatterySaver),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
            Self::BatterySaver => "battery_saver",
        }
    }
}

/// CPU / RAM / VRAM utilization thresholds triggering progressive resource pressure throttling.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ResourcePressureThresholds {
    pub elevated_cpu_percent: f32,
    pub high_cpu_percent: f32,
    pub critical_cpu_percent: f32,
    pub elevated_ram_percent: f64,
    pub high_ram_percent: f64,
    pub critical_ram_percent: f64,
    pub elevated_vram_percent: f64,
    pub high_vram_percent: f64,
    pub critical_vram_percent: f64,
}

impl Default for ResourcePressureThresholds {
    fn default() -> Self {
        Self {
            elevated_cpu_percent: 70.0,
            high_cpu_percent: 85.0,
            critical_cpu_percent: 95.0,
            elevated_ram_percent: 75.0,
            high_ram_percent: 85.0,
            critical_ram_percent: 92.0,
            elevated_vram_percent: 75.0,
            high_vram_percent: 85.0,
            critical_vram_percent: 93.0,
        }
    }
}

/// Model residency preference on local GPU VRAM (bounded by hardware 95% ceiling).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModelResidencyPolicy {
    UnloadAfterUse,
    #[default]
    SingleResidentPreferred,
    KeepWarm,
}

/// Idle maintenance controls triggered only after configured foreground inactivity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct IdleMaintenancePolicy {
    pub checkpoint_wal_on_idle: bool,
    pub idle_threshold_secs: u64,
    pub prune_expired_screenshots: bool,
}

impl Default for IdleMaintenancePolicy {
    fn default() -> Self {
        Self {
            checkpoint_wal_on_idle: true,
            idle_threshold_secs: 120,
            prune_expired_screenshots: true,
        }
    }
}

/// Central adaptive efficiency configuration tailored for Ryzen 7 7840HS + RTX 4060 8GB + 16GB RAM.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PerformancePolicyConfig {
    pub runtime_mode: RuntimeMode,
    pub max_concurrent_workflows: usize,
    pub max_concurrent_inference: usize,
    pub max_concurrent_browser_sessions: usize,
    pub max_background_tasks: usize,
    pub max_embedding_batch_size: usize,
    pub max_memory_cache_bytes: usize,
    pub max_retained_screenshots: usize,
    pub background_polling_interval_ms: u64,
    pub resource_pressure_thresholds: ResourcePressureThresholds,
    pub model_residency_policy: ModelResidencyPolicy,
    pub battery_aware_execution: bool,
    pub idle_maintenance_policy: IdleMaintenancePolicy,
}

impl Default for PerformancePolicyConfig {
    fn default() -> Self {
        Self {
            runtime_mode: RuntimeMode::Auto,
            max_concurrent_workflows: 2,
            max_concurrent_inference: 1,
            max_concurrent_browser_sessions: 2,
            max_background_tasks: 4,
            max_embedding_batch_size: 16,
            max_memory_cache_bytes: 64 * 1024 * 1024,
            max_retained_screenshots: 8,
            background_polling_interval_ms: 5_000,
            resource_pressure_thresholds: ResourcePressureThresholds::default(),
            model_residency_policy: ModelResidencyPolicy::SingleResidentPreferred,
            battery_aware_execution: true,
            idle_maintenance_policy: IdleMaintenancePolicy::default(),
        }
    }
}

/// Authoritative backend engine selector for staged cutover & rollback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackendEngine {
    #[default]
    Rust,
    Python,
}

/// Filesystem paths resolved relative to the SON workspace root.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PathsConfig {
    pub root_dir: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub memory_dir: PathBuf,
    pub screenshots_dir: PathBuf,
    pub skills_dir: PathBuf,
    pub python_dir: PathBuf,
}

impl PathsConfig {
    /// Construct standard SON directory layout from `root_dir`.
    pub fn from_root(root_dir: impl Into<PathBuf>) -> Self {
        let root_dir = root_dir.into();
        Self {
            config_dir: root_dir.join("config"),
            data_dir: root_dir.join("data"),
            logs_dir: root_dir.join("logs"),
            memory_dir: root_dir.join("memory"),
            screenshots_dir: root_dir.join("screenshots"),
            skills_dir: root_dir.join("skills"),
            python_dir: root_dir.join("python"),
            root_dir,
        }
    }

    /// Ensure runtime directories exist on disk.
    pub fn ensure_directories(&self) -> Result<(), ConfigError> {
        for dir in [
            &self.config_dir,
            &self.data_dir,
            &self.logs_dir,
            &self.memory_dir,
            &self.screenshots_dir,
        ] {
            if !dir.exists() {
                fs::create_dir_all(dir).map_err(|source| ConfigError::Io {
                    path: dir.clone(),
                    source,
                })?;
            }
        }
        Ok(())
    }
}

fn default_planner_model() -> String {
    "Qwen3:8b".to_string()
}

/// Migrate deprecated local default model tags to the current 5-model stack while preserving
/// any explicit custom user selections.
pub fn migrate_legacy_model_name(model: &str) -> String {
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

/// Local LLM & Ollama model settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ModelsConfig {
    pub ollama_host: String,
    pub main_model: String,
    pub coding_model: String,
    #[serde(default = "default_planner_model")]
    pub planner_model: String,
    pub vision_model: String,
    pub embed_model: String,
    pub temperature: f32,
    pub context_window: u32,
    pub stream: bool,
    pub max_tool_turns: u32,
    pub tool_calling_enabled: bool,
    pub keep_alive: String,
    pub num_gpu: i32,
    pub num_predict: i32,
    pub num_batch: u32,
    pub num_thread: u32,
}

impl Default for ModelsConfig {
    fn default() -> Self {
        Self {
            ollama_host: "http://localhost:11434".to_string(),
            main_model: "qwen3.5:4b".to_string(),
            coding_model: "mimo-v2.6".to_string(),
            planner_model: "Qwen3:8b".to_string(),
            vision_model: "qwen3-vl:8b".to_string(),
            embed_model: "nomic-embed-text:latest".to_string(),
            temperature: 0.7,
            context_window: 4096,
            stream: true,
            max_tool_turns: 5,
            tool_calling_enabled: true,
            keep_alive: "30m".to_string(),
            num_gpu: 99,
            num_predict: 512,
            num_batch: 1024,
            num_thread: 8,
        }
    }
}

/// Hardware VRAM & compute cap settings tailored to RTX 4060 Laptop GPU (8 GB VRAM).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GpuConfig {
    pub total_vram_mb: f64,
    pub safety_margin_mb: f64,
    pub max_util_percent: f64,
    pub max_vram_percent: f64,
}

impl Default for GpuConfig {
    fn default() -> Self {
        Self {
            total_vram_mb: 8188.0,
            safety_margin_mb: 512.0,
            max_util_percent: 95.0,
            max_vram_percent: 95.0,
        }
    }
}

/// Audio, VAD, STT, TTS, and Wake-word configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VoiceConfig {
    pub sample_rate: u32,
    pub channels: u16,
    pub vad_silence_threshold: f32,
    pub vad_silence_duration: f32,
    pub wakeword_enabled: bool,
    pub wakeword_model: String,
    pub wakeword_threshold: f32,
    pub whisper_model: String,
    pub whisper_device: String,
    pub whisper_compute_type: String,
    pub whisper_cli_path: Option<String>,
    pub whisper_model_path: Option<String>,
    pub piper_model_path: String,
    pub piper_config_path: String,
    pub tts_sample_rate: u32,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            sample_rate: 16000,
            channels: 1,
            vad_silence_threshold: 0.015,
            vad_silence_duration: 1.2,
            wakeword_enabled: false,
            wakeword_model: "hey_jarvis".to_string(),
            wakeword_threshold: 0.5,
            whisper_model: "medium".to_string(),
            whisper_device: "cuda".to_string(),
            whisper_compute_type: "float16".to_string(),
            whisper_cli_path: None,
            whisper_model_path: None,
            piper_model_path: "models/en_US-lessac-medium.onnx".to_string(),
            piper_config_path: "models/en_US-lessac-medium.onnx.json".to_string(),
            tts_sample_rate: 22050,
        }
    }
}

/// Screen vision & privacy camera settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct VisionConfig {
    pub vision_enabled: bool,
    pub camera_enabled: bool,
    pub camera_auto_start: bool,
    pub camera_event_loop_enabled: bool,
}

impl Default for VisionConfig {
    fn default() -> Self {
        Self {
            vision_enabled: true,
            camera_enabled: true,
            camera_auto_start: false,
            camera_event_loop_enabled: false,
        }
    }
}

/// IPC, WebSocket, and feature toggles for the Rust runtime.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RuntimeSettings {
    pub ipc_pipe_name: String,
    pub ws_host: String,
    pub ws_port: u16,
    pub internet_enabled: bool,
    pub command_timeout_secs: u64,
    pub max_ipc_message_bytes: usize,
    pub event_bus_capacity: usize,
    pub backend_engine: BackendEngine,
    pub allow_python_workers: bool,
}

impl Default for RuntimeSettings {
    fn default() -> Self {
        Self {
            ipc_pipe_name: r"\\.\pipe\son_desktop_ipc".to_string(),
            ws_host: "127.0.0.1".to_string(),
            ws_port: 8765,
            internet_enabled: true,
            command_timeout_secs: 60,
            max_ipc_message_bytes: 10 * 1024 * 1024,
            event_bus_capacity: 512,
            backend_engine: BackendEngine::Rust,
            allow_python_workers: true,
        }
    }
}

/// Staged subsystem migration flags ensuring a single authoritative engine per layer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct MigrationFlags {
    pub enable_rust_config: bool,
    pub enable_rust_models: bool,
    pub enable_rust_windows: bool,
    pub enable_rust_security: bool,
    pub enable_rust_memory: bool,
    pub enable_rust_mcp: bool,
    pub enable_rust_orchestrator: bool,
    pub enable_rust_ipc: bool,
}

/// Optional Python AI/ML and document worker runtime configuration (`config/son.toml [python]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PythonExtensionConfig {
    pub enabled: bool,
    pub configured_executable: Option<String>,
    pub allow_system_python_fallback: bool,
    pub max_concurrent_workers: usize,
    pub idle_shutdown_secs: u64,
    pub default_timeout_ms: u64,
    pub default_memory_budget_mb: u64,
}

impl Default for PythonExtensionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            configured_executable: None,
            allow_system_python_fallback: false,
            max_concurrent_workers: 2,
            idle_shutdown_secs: 120,
            default_timeout_ms: 30_000,
            default_memory_budget_mb: 512,
        }
    }
}

/// Reference to an environment secret (never stores the raw secret itself).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecretRef {
    pub env_var: String,
}

impl SecretRef {
    pub fn new(env_var: impl Into<String>) -> Self {
        Self {
            env_var: env_var.into(),
        }
    }

    /// Resolve secret value from environment at runtime without persisting it.
    pub fn resolve(&self) -> Option<String> {
        env::var(&self.env_var)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }
}

/// Raw TOML configuration schema (`config/son.toml`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct TomlFileSchema {
    pub models: ModelsConfig,
    pub gpu: GpuConfig,
    pub voice: VoiceConfig,
    pub vision: VisionConfig,
    pub runtime: RuntimeSettings,
    pub performance: PerformancePolicyConfig,
    pub migration: MigrationFlags,
    pub python: PythonExtensionConfig,
    pub secret_refs: BTreeMap<String, String>,
}

/// Legacy `data/app_settings.json` fields shared with `SON.Desktop`.
#[derive(Debug, Deserialize, Default)]
struct AppSettingsJson {
    #[serde(rename = "DefaultModel")]
    default_model: Option<String>,
    #[serde(rename = "OllamaHost")]
    ollama_host: Option<String>,
    #[serde(rename = "RuntimeMode")]
    runtime_mode: Option<String>,
}

/// Master strongly typed application configuration for SON V3.
#[derive(Debug, Clone, PartialEq)]
pub struct SonConfig {
    pub paths: PathsConfig,
    pub models: ModelsConfig,
    pub gpu: GpuConfig,
    pub voice: VoiceConfig,
    pub vision: VisionConfig,
    pub runtime: RuntimeSettings,
    pub performance: PerformancePolicyConfig,
    pub migration: MigrationFlags,
    pub python: PythonExtensionConfig,
    pub secret_refs: BTreeMap<String, SecretRef>,
}

impl SonConfig {
    /// Load configuration using `SON_ROOT_DIR` (or auto-detected `C:\AI\SON` / cwd),
    /// optional `config/son.toml`, `data/app_settings.json`, and environment overrides.
    pub fn load() -> Result<Self, ConfigError> {
        let root_dir = detect_root_dir();
        Self::load_from_root(&root_dir)
    }

    /// Load and validate configuration rooted at `root_dir`.
    pub fn load_from_root(root_dir: &Path) -> Result<Self, ConfigError> {
        let paths = PathsConfig::from_root(root_dir);
        let toml_path = paths.config_dir.join("son.toml");

        // Load optional `config/son.toml` as raw TOML first so plaintext secret inspection
        // runs before strongly-typed serde deserialization can ignore unknown keys.
        let mut schema = if toml_path.exists() {
            let raw = fs::read_to_string(&toml_path).map_err(|source| ConfigError::Io {
                path: toml_path.clone(),
                source,
            })?;
            let value: toml::Value =
                toml::from_str(&raw).map_err(|source| ConfigError::TomlParse {
                    path: toml_path.clone(),
                    source: Box::new(source),
                })?;
            reject_plaintext_secrets(&value)?;
            value
                .try_into::<TomlFileSchema>()
                .map_err(|source| ConfigError::TomlParse {
                    path: toml_path,
                    source: Box::new(source),
                })?
        } else {
            TomlFileSchema::default()
        };

        // Preserve user settings configured via C# WPF desktop (`data/app_settings.json`)
        let app_settings_path = paths.data_dir.join("app_settings.json");
        if app_settings_path.exists() {
            if let Ok(raw_json) = fs::read_to_string(&app_settings_path) {
                if let Ok(app_settings) = serde_json::from_str::<AppSettingsJson>(&raw_json) {
                    if let Some(model) = app_settings.default_model.filter(|s| !s.trim().is_empty())
                    {
                        schema.models.main_model = model;
                    }
                    if let Some(host) = app_settings.ollama_host.filter(|s| !s.trim().is_empty()) {
                        schema.models.ollama_host = host;
                    }
                    if let Some(mode_raw) = app_settings
                        .runtime_mode
                        .as_deref()
                        .and_then(RuntimeMode::from_str_lossy)
                    {
                        schema.performance.runtime_mode = mode_raw;
                    }
                }
            }
        }

        // Standard environment variable overrides (matching core/config.py)
        apply_env_overrides(&mut schema);

        // Migrate legacy default model tags non-destructively without touching custom choices.
        schema.models.main_model = migrate_legacy_model_name(&schema.models.main_model);
        schema.models.coding_model = migrate_legacy_model_name(&schema.models.coding_model);
        schema.models.planner_model = migrate_legacy_model_name(&schema.models.planner_model);

        // Secret aliases only name environment variables; values are resolved lazily via `SecretRef::resolve`.
        let mut secret_refs = BTreeMap::new();
        secret_refs.insert("ipc_token".to_string(), SecretRef::new("SON_IPC_TOKEN"));
        secret_refs.insert("e2b_api_key".to_string(), SecretRef::new("E2B_API_KEY"));
        for (alias, env_name) in schema.secret_refs {
            secret_refs.insert(alias, SecretRef::new(env_name));
        }

        let cfg = Self {
            paths,
            models: schema.models,
            gpu: schema.gpu,
            voice: schema.voice,
            vision: schema.vision,
            runtime: schema.runtime,
            performance: schema.performance,
            migration: schema.migration,
            python: schema.python,
            secret_refs,
        };

        cfg.validate()?;
        Ok(cfg)
    }

    /// Enforce structural, security, and hardware safety invariants on configuration.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if !(0.0..=2.0).contains(&self.models.temperature) {
            return Err(ConfigError::Validation {
                field: "models.temperature",
                message: format!("must be in [0.0, 2.0], got {}", self.models.temperature),
            });
        }
        if self.models.context_window < 256 {
            return Err(ConfigError::Validation {
                field: "models.context_window",
                message: "must be at least 256 tokens".to_string(),
            });
        }
        // Guard hardware safety caps: never allow GPU compute or VRAM budgets above 95%.
        if self.gpu.max_util_percent <= 0.0 || self.gpu.max_util_percent > 95.0 {
            return Err(ConfigError::Validation {
                field: "gpu.max_util_percent",
                message: format!(
                    "hardware ceiling cannot exceed 95.0%, got {}",
                    self.gpu.max_util_percent
                ),
            });
        }
        if self.gpu.max_vram_percent <= 0.0 || self.gpu.max_vram_percent > 95.0 {
            return Err(ConfigError::Validation {
                field: "gpu.max_vram_percent",
                message: format!(
                    "VRAM ceiling cannot exceed 95.0%, got {}",
                    self.gpu.max_vram_percent
                ),
            });
        }
        // Guard local attack surface: pipe must stay in `\\.\pipe\` and WebSocket on loopback only.
        if !self.runtime.ipc_pipe_name.starts_with(r"\\.\pipe\") {
            return Err(ConfigError::Validation {
                field: "runtime.ipc_pipe_name",
                message: "IPC pipe name must stay under local Windows \\\\.\\pipe\\ namespace"
                    .to_string(),
            });
        }
        if self.runtime.ws_host != "127.0.0.1" && self.runtime.ws_host != "localhost" {
            return Err(ConfigError::Validation {
                field: "runtime.ws_host",
                message: "WebSocket gateway must bind strictly to loopback (127.0.0.1)".to_string(),
            });
        }
        if self.runtime.max_ipc_message_bytes == 0
            || self.runtime.max_ipc_message_bytes > 32 * 1024 * 1024
        {
            return Err(ConfigError::Validation {
                field: "runtime.max_ipc_message_bytes",
                message: "must be between 1 byte and 32 MiB".to_string(),
            });
        }
        if !(1..=8).contains(&self.performance.max_concurrent_workflows) {
            return Err(ConfigError::Validation {
                field: "performance.max_concurrent_workflows",
                message: "must be in 1..=8".to_string(),
            });
        }
        if !(1..=4).contains(&self.performance.max_concurrent_inference) {
            return Err(ConfigError::Validation {
                field: "performance.max_concurrent_inference",
                message: "must be in 1..=4".to_string(),
            });
        }
        if !(1..=4).contains(&self.performance.max_concurrent_browser_sessions) {
            return Err(ConfigError::Validation {
                field: "performance.max_concurrent_browser_sessions",
                message: "must be in 1..=4".to_string(),
            });
        }
        if !(1..=16).contains(&self.performance.max_background_tasks) {
            return Err(ConfigError::Validation {
                field: "performance.max_background_tasks",
                message: "must be in 1..=16".to_string(),
            });
        }
        if !(1..=64).contains(&self.performance.max_embedding_batch_size) {
            return Err(ConfigError::Validation {
                field: "performance.max_embedding_batch_size",
                message: "must be in 1..=64".to_string(),
            });
        }
        if !(4 * 1024 * 1024..=1024 * 1024 * 1024)
            .contains(&self.performance.max_memory_cache_bytes)
        {
            return Err(ConfigError::Validation {
                field: "performance.max_memory_cache_bytes",
                message: "must be between 4 MiB and 1024 MiB".to_string(),
            });
        }
        if !(1..=32).contains(&self.performance.max_retained_screenshots) {
            return Err(ConfigError::Validation {
                field: "performance.max_retained_screenshots",
                message: "must be in 1..=32".to_string(),
            });
        }
        if !(500..=120_000).contains(&self.performance.background_polling_interval_ms) {
            return Err(ConfigError::Validation {
                field: "performance.background_polling_interval_ms",
                message: "must be in 500..=120000 ms".to_string(),
            });
        }
        // Pressure thresholds must be strictly monotonic so governor transitions stay unambiguous.
        let t = &self.performance.resource_pressure_thresholds;
        if !(t.elevated_ram_percent < t.high_ram_percent
            && t.high_ram_percent < t.critical_ram_percent
            && t.elevated_vram_percent < t.high_vram_percent
            && t.high_vram_percent < t.critical_vram_percent
            && t.elevated_cpu_percent < t.high_cpu_percent
            && t.high_cpu_percent < t.critical_cpu_percent)
        {
            return Err(ConfigError::Validation {
                field: "performance.resource_pressure_thresholds",
                message: "thresholds must satisfy elevated < high < critical".to_string(),
            });
        }
        Ok(())
    }

    /// Maximum allowed VRAM allocation in megabytes under configured ceiling.
    pub fn max_allowed_vram_mb(&self) -> f64 {
        self.gpu.total_vram_mb * (self.gpu.max_vram_percent / 100.0)
    }
}

// Resolve workspace root: explicit `SON_ROOT_DIR` -> cwd containing solution/Cargo -> `C:\AI\SON` -> cwd.
fn detect_root_dir() -> PathBuf {
    if let Ok(explicit) = env::var("SON_ROOT_DIR") {
        let p = PathBuf::from(explicit);
        if p.exists() {
            return p;
        }
    }
    if let Ok(cwd) = env::current_dir() {
        if cwd.join("SON.sln").exists() || cwd.join("Cargo.toml").exists() {
            return cwd;
        }
    }
    let default_win = PathBuf::from(r"C:\AI\SON");
    if default_win.exists() {
        return default_win;
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn apply_env_overrides(schema: &mut TomlFileSchema) {
    if let Ok(v) = env::var("OLLAMA_HOST") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            schema.models.ollama_host = if trimmed.contains("://") {
                trimmed.to_string()
            } else {
                format!("http://{trimmed}")
            };
        }
    }
    if let Ok(v) = env::var("SON_MAIN_MODEL") {
        if !v.trim().is_empty() {
            schema.models.main_model = v;
        }
    }
    if let Ok(v) = env::var("SON_CODING_MODEL") {
        if !v.trim().is_empty() {
            schema.models.coding_model = v;
        }
    }
    if let Ok(v) = env::var("SON_PLANNER_MODEL") {
        if !v.trim().is_empty() {
            schema.models.planner_model = v;
        }
    }
    if let Ok(v) = env::var("SON_VISION_MODEL") {
        if !v.trim().is_empty() {
            schema.models.vision_model = v;
        }
    }
    if let Ok(v) = env::var("SON_EMBED_MODEL") {
        if !v.trim().is_empty() {
            schema.models.embed_model = v;
        }
    }
    if let Ok(v) = env::var("SON_WHISPER_CLI") {
        if !v.trim().is_empty() {
            schema.voice.whisper_cli_path = Some(v);
        }
    }
    if let Ok(v) = env::var("SON_WHISPER_MODEL") {
        if !v.trim().is_empty() {
            schema.voice.whisper_model_path = Some(v);
        }
    }
    if let Ok(v) = env::var("SON_BACKEND_ENGINE") {
        match v.trim().to_ascii_lowercase().as_str() {
            "python" => schema.runtime.backend_engine = BackendEngine::Python,
            "rust" => schema.runtime.backend_engine = BackendEngine::Rust,
            _ => {}
        }
    }
    if let Ok(v) = env::var("SON_RUNTIME_MODE") {
        if let Some(mode) = RuntimeMode::from_str_lossy(&v) {
            schema.performance.runtime_mode = mode;
        }
    }
    if let Ok(v) = env::var("SON_PYTHON_EXE") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            schema.python.configured_executable = Some(trimmed.to_string());
        }
    }
    if let Ok(v) = env::var("SON_PYTHON_ENABLED") {
        match v.trim().to_ascii_lowercase().as_str() {
            "0" | "false" | "no" | "off" => schema.python.enabled = false,
            "1" | "true" | "yes" | "on" => schema.python.enabled = true,
            _ => {}
        }
    }
    if let Ok(v) = env::var("SON_PYTHON_MAX_CONCURRENCY") {
        if let Ok(parsed) = v.trim().parse::<usize>() {
            schema.python.max_concurrent_workers = parsed.clamp(1, 8);
        }
    }
}

// Recursively reject forbidden plaintext secret keys anywhere in the TOML tree,
// except inside the top-level `secret_refs` table where env var names are stored.
fn reject_plaintext_secrets(value: &toml::Value) -> Result<(), ConfigError> {
    const FORBIDDEN_KEYS: &[&str] = &[
        "api_key",
        "secret_key",
        "password",
        "auth_token",
        "private_key",
        "e2b_api_key",
        "github_token",
    ];
    if let toml::Value::Table(table) = value {
        for (k, v) in table {
            let lower = k.to_ascii_lowercase();
            if lower != "secret_refs" && FORBIDDEN_KEYS.contains(&lower.as_str()) {
                return Err(ConfigError::PlaintextSecretForbidden { key: k.clone() });
            }
            reject_plaintext_secrets(v)?;
        }
    } else if let toml::Value::Array(items) = value {
        for item in items {
            reject_plaintext_secrets(item)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn loads_defaults_when_no_toml_exists() {
        let dir = TempDir::new().expect("temp dir");
        let cfg = SonConfig::load_from_root(dir.path()).expect("default config");
        assert_eq!(cfg.models.main_model, "qwen3.5:4b");
        assert_eq!(cfg.models.coding_model, "mimo-v2.6");
        assert_eq!(cfg.models.planner_model, "Qwen3:8b");
        assert_eq!(cfg.models.vision_model, "qwen3-vl:8b");
        assert_eq!(cfg.models.embed_model, "nomic-embed-text:latest");
        assert_eq!(cfg.models.context_window, 4096);
        assert!((cfg.gpu.max_vram_percent - 95.0).abs() < f64::EPSILON);
        assert_eq!(cfg.runtime.ipc_pipe_name, r"\\.\pipe\son_desktop_ipc");
        assert_eq!(cfg.runtime.ws_host, "127.0.0.1");
        assert_eq!(cfg.runtime.ws_port, 8765);
    }

    #[test]
    fn migrates_legacy_default_models_while_preserving_custom_models() {
        let dir = TempDir::new().expect("temp dir");
        let cfg_dir = dir.path().join("config");
        let data_dir = dir.path().join("data");
        fs::create_dir_all(&cfg_dir).expect("mkdir config");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::write(
            cfg_dir.join("son.toml"),
            "[models]\nmain_model = \"llama3.2:latest\"\ncoding_model = \"qwen2.5-coder:7b\"\n",
        )
        .expect("write toml");
        fs::write(
            data_dir.join("app_settings.json"),
            r#"{"DefaultModel": "llama3.2:latest"}"#,
        )
        .expect("write settings");

        let cfg = SonConfig::load_from_root(dir.path()).expect("migrated config");
        assert_eq!(cfg.models.main_model, "qwen3.5:4b");
        assert_eq!(cfg.models.coding_model, "mimo-v2.6");
        assert_eq!(cfg.models.planner_model, "Qwen3:8b");
    }

    #[test]
    fn loads_app_settings_json_compatibility() {
        let dir = TempDir::new().expect("temp dir");
        let data_dir = dir.path().join("data");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::write(
            data_dir.join("app_settings.json"),
            r#"{"DefaultModel": "Qwen3:8b", "OllamaHost": "http://127.0.0.1:11434"}"#,
        )
        .expect("write settings");

        let cfg = SonConfig::load_from_root(dir.path()).expect("load config");
        assert_eq!(cfg.models.main_model, "Qwen3:8b");
        assert_eq!(cfg.models.ollama_host, "http://127.0.0.1:11434");
    }

    #[test]
    fn rejects_plaintext_secret_in_toml() {
        let dir = TempDir::new().expect("temp dir");
        let cfg_dir = dir.path().join("config");
        fs::create_dir_all(&cfg_dir).expect("mkdir config");
        fs::write(cfg_dir.join("son.toml"), "api_key = \"sk-secret-123\"\n").expect("write toml");

        let err = SonConfig::load_from_root(dir.path()).expect_err("must block plaintext secret");
        assert!(matches!(err, ConfigError::PlaintextSecretForbidden { .. }));
    }

    #[test]
    fn enforces_gpu_95_percent_safety_ceiling() {
        let dir = TempDir::new().expect("temp dir");
        let cfg_dir = dir.path().join("config");
        fs::create_dir_all(&cfg_dir).expect("mkdir config");
        fs::write(cfg_dir.join("son.toml"), "[gpu]\nmax_vram_percent = 99.0\n")
            .expect("write toml");

        let err = SonConfig::load_from_root(dir.path()).expect_err("must reject >95% VRAM cap");
        assert!(matches!(
            err,
            ConfigError::Validation {
                field: "gpu.max_vram_percent",
                ..
            }
        ));
    }
}
