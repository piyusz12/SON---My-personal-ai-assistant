//! Defensive tool catalog, schema validator, and async handler dispatcher (`DefensiveToolRegistry`).
//!
//! Role in SON: Central source of truth for all built-in, skill-manifest, and MCP tools.
//! Queried by `HostAgent` (`to_ollama_tools_arc`) to advertise schemas to the LLM and invoked
//! by `ActionExecutor` (`dispatch`) after `SecurityPolicyEngine` authorization.
//! Invariants:
//! - Every `register` / `unregister` bumps an atomic `generation` counter so `ollama_schema_cache`
//!   rebuilds tool schemas only when the catalog actually changes.
//! - `validate_arguments` rejects non-object payloads, missing required keys, type mismatches,
//!   and out-of-enum values before any handler runs.
//! - `load_skill_manifests` preserves existing runtime handlers if manifests load after bootstrap.

use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_security::policy::RiskTier;
use std::collections::HashMap;
use std::fs;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use thiserror::Error;

pub type BoxToolFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Value, ToolRegistryError>> + Send + 'a>>;
pub type ToolHandler = Arc<dyn Fn(Value) -> BoxToolFuture<'static> + Send + Sync>;

/// Errors returned during tool lookup, argument validation, manifest loading, or handler execution.
#[derive(Debug, Error)]
pub enum ToolRegistryError {
    #[error("Security Error: tool '{0}' is not registered in DefensiveToolRegistry.")]
    UnregisteredTool(String),

    #[error("Tool '{0}' is currently disabled.")]
    DisabledTool(String),

    #[error("Parameter validation failed for tool '{tool}': {reason}")]
    ValidationError { tool: String, reason: String },

    #[error("Tool execution failed for '{tool}': {message}")]
    ExecutionFailed { tool: String, message: String },

    #[error("Manifest load failed: {0}")]
    ManifestError(String),
}

/// Logical capability group used for UI filtering and skill organization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCategory {
    Windows,
    Browser,
    Files,
    Terminal,
    Docker,
    Git,
    Vscode,
    Monitoring,
    Web,
    Memory,
    Vision,
    Automation,
    Sandbox,
    Mcp,
    General,
}

/// JSON Schema subset describing a single tool input parameter.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolParameterSpec {
    #[serde(rename = "type")]
    pub param_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, rename = "enum", skip_serializing_if = "Option::is_none")]
    pub enum_values: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Value>,
}

/// Complete metadata, risk classification, and schema definition for a registered tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub category: ToolCategory,
    pub execution_tier: String,
    pub risk_tier: RiskTier,
    pub timeout_seconds: f64,
    pub requires_approval: bool,
    pub parameters: HashMap<String, ToolParameterSpec>,
    pub required: Vec<String>,
    pub enabled: bool,
    pub is_mcp: bool,
    pub mcp_server: Option<String>,
}

/// Unified V8.0 capability descriptor derived cleanly from a registered `ToolDefinition`
/// without breaking existing struct constructors across the workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCapabilityDescriptor {
    pub name: String,
    pub description: String,
    pub category: ToolCategory,
    pub risk_tier: RiskTier,
    pub timeout_seconds: f64,
    pub requires_approval: bool,
    pub input_schema: Value,
    pub output_schema: Value,
    pub permissions: Vec<String>,
    pub supports_cancellation: bool,
    pub idempotent: bool,
    pub enabled: bool,
    pub is_mcp: bool,
}

impl ToolDefinition {
    /// Builds a V8.0 unified capability descriptor for planner tool selection and UI inspection.
    pub fn to_capability_descriptor(&self) -> ToolCapabilityDescriptor {
        let lower = self.name.to_ascii_lowercase();
        let mut perms = Vec::new();
        match self.category {
            ToolCategory::Files => perms.push("filesystem".to_string()),
            ToolCategory::Browser => perms.push("browser_cdp".to_string()),
            ToolCategory::Windows => perms.push("windows_ui".to_string()),
            ToolCategory::Terminal => perms.push("controlled_shell".to_string()),
            ToolCategory::Git => perms.push("git_repo".to_string()),
            ToolCategory::Docker => perms.push("docker_engine".to_string()),
            ToolCategory::Vscode => perms.push("vscode_workspace".to_string()),
            ToolCategory::Monitoring => perms.push("host_telemetry".to_string()),
            ToolCategory::Web => perms.push("network_public_url".to_string()),
            ToolCategory::Memory => perms.push("profile_memory".to_string()),
            ToolCategory::Vision => perms.push("screen_vision".to_string()),
            ToolCategory::Automation => perms.push("automation_scheduler".to_string()),
            ToolCategory::Sandbox => perms.push("python_sandbox".to_string()),
            ToolCategory::Mcp => perms.push("mcp_external".to_string()),
            ToolCategory::General => perms.push("general".to_string()),
        }
        if self.requires_approval || self.risk_tier == RiskTier::High {
            perms.push("explicit_user_approval".to_string());
        }
        let idempotent = lower.starts_with("get_")
            || lower.starts_with("list_")
            || lower.starts_with("read_")
            || lower.starts_with("search_")
            || lower.starts_with("inspect_")
            || lower.contains("status")
            || lower.contains("diff")
            || lower.contains("probe");
        let supports_cancellation = matches!(
            self.category,
            ToolCategory::Browser
                | ToolCategory::Web
                | ToolCategory::Sandbox
                | ToolCategory::Terminal
                | ToolCategory::Vision
                | ToolCategory::Automation
                | ToolCategory::Mcp
        ) || self.timeout_seconds >= 10.0;
        let schema = self.to_ollama_schema();
        let input_schema = schema
            .get("function")
            .and_then(|f| f.get("parameters"))
            .cloned()
            .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
        ToolCapabilityDescriptor {
            name: self.name.clone(),
            description: self.description.clone(),
            category: self.category,
            risk_tier: self.risk_tier,
            timeout_seconds: self.timeout_seconds,
            requires_approval: self.requires_approval,
            input_schema,
            output_schema: json!({
                "type": "object",
                "properties": {
                    "success": { "type": "boolean" },
                    "output": { "type": "string" },
                    "error": { "type": ["string", "null"] }
                },
                "required": ["success"]
            }),
            permissions: perms,
            supports_cancellation,
            idempotent,
            enabled: self.enabled,
            is_mcp: self.is_mcp,
        }
    }

    /// Serializes this tool definition into the Ollama/OpenAI `function` JSON tool schema.
    pub fn to_ollama_schema(&self) -> Value {
        let mut properties = serde_json::Map::new();
        for (name, spec) in &self.parameters {
            let mut obj = serde_json::Map::new();
            obj.insert("type".to_string(), json!(spec.param_type));
            obj.insert("description".to_string(), json!(spec.description));
            if let Some(ev) = &spec.enum_values {
                obj.insert("enum".to_string(), json!(ev));
            }
            if let Some(def) = &spec.default {
                obj.insert("default".to_string(), def.clone());
            }
            if let Some(items) = &spec.items {
                obj.insert("items".to_string(), items.clone());
            }
            properties.insert(name.clone(), Value::Object(obj));
        }

        json!({
            "type": "function",
            "function": {
                "name": self.name,
                "description": self.description,
                "parameters": {
                    "type": "object",
                    "properties": properties,
                    "required": self.required,
                }
            }
        })
    }

    /// Validates that `args` is a JSON object satisfying all `required`, type, and `enum` constraints.
    pub fn validate_arguments(&self, args: &Value) -> Result<Value, ToolRegistryError> {
        let obj = match args {
            Value::Null => serde_json::Map::new(),
            Value::Object(m) => m.clone(),
            _ => {
                return Err(ToolRegistryError::ValidationError {
                    tool: self.name.clone(),
                    reason: "Arguments must be a JSON object.".to_string(),
                });
            }
        };

        for req in &self.required {
            match obj.get(req) {
                None | Some(Value::Null) => {
                    return Err(ToolRegistryError::ValidationError {
                        tool: self.name.clone(),
                        reason: format!("Missing required parameter '{req}'."),
                    });
                }
                _ => {}
            }
        }

        for (key, val) in &obj {
            if let Some(spec) = self.parameters.get(key) {
                if !val.is_null() && !matches_json_type(val, &spec.param_type) {
                    return Err(ToolRegistryError::ValidationError {
                        tool: self.name.clone(),
                        reason: format!(
                            "Parameter '{key}' expected type '{}', got {}",
                            spec.param_type, val
                        ),
                    });
                }
                if let Some(allowed) = &spec.enum_values {
                    if !allowed.contains(val) {
                        return Err(ToolRegistryError::ValidationError {
                            tool: self.name.clone(),
                            reason: format!(
                                "Parameter '{key}' value {val} is not in allowed enum set"
                            ),
                        });
                    }
                }
            }
        }

        Ok(Value::Object(obj))
    }
}

fn matches_json_type(val: &Value, expected: &str) -> bool {
    match expected {
        "string" => val.is_string(),
        "integer" => val.as_i64().is_some() || val.as_u64().is_some(),
        "number" => val.is_number(),
        "boolean" => val.is_boolean(),
        "array" => val.is_array(),
        "object" => val.is_object(),
        _ => true,
    }
}

/// Deserialized tool entry from a `skills/<name>/manifest.json` file.
#[derive(Debug, Clone, Deserialize)]
pub struct SkillManifestTool {
    pub name: String,
    pub description: String,
    #[serde(default = "default_tier")]
    pub execution_tier: String,
    #[serde(default = "default_risk")]
    pub risk_tier: String,
    #[serde(default = "default_timeout")]
    pub timeout: f64,
    #[serde(default)]
    pub requires_approval: bool,
    #[serde(default)]
    pub parameters: HashMap<String, ToolParameterSpec>,
    #[serde(default)]
    pub required: Vec<String>,
}

fn default_tier() -> String {
    "tier1_native".to_string()
}

fn default_risk() -> String {
    "READ".to_string()
}

fn default_timeout() -> f64 {
    15.0
}

/// Deserialized workspace skill bundle loaded from `skills/<name>/manifest.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct SkillManifest {
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub description: String,
    #[serde(default)]
    pub triggers: Vec<String>,
    #[serde(default)]
    pub tools: Vec<SkillManifestTool>,
}

#[derive(Clone)]
struct RegisteredEntry {
    definition: ToolDefinition,
    handler: Option<ToolHandler>,
}

/// Central security-gated tool catalog & dispatch registry.
#[derive(Clone, Default)]
pub struct DefensiveToolRegistry {
    tools: Arc<DashMap<String, RegisteredEntry>>,
    manifests: Arc<DashMap<String, SkillManifest>>,
    generation: Arc<AtomicU64>,
    ollama_schema_cache: Arc<RwLock<(u64, Arc<Vec<Value>>)>>,
}

impl std::fmt::Debug for DefensiveToolRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DefensiveToolRegistry")
            .field("tool_count", &self.tools.len())
            .field("manifest_count", &self.manifests.len())
            .finish()
    }
}

impl DefensiveToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers or replaces a tool definition and optional async handler, bumping `generation`.
    pub fn register(&self, definition: ToolDefinition, handler: Option<ToolHandler>) {
        self.tools.insert(
            definition.name.clone(),
            RegisteredEntry {
                definition,
                handler,
            },
        );
        self.generation.fetch_add(1, Ordering::Release);
    }

    pub fn unregister(&self, name: &str) -> bool {
        let removed = self.tools.remove(name).is_some();
        if removed {
            self.generation.fetch_add(1, Ordering::Release);
        }
        removed
    }

    /// Toggles `definition.enabled` in-place while preserving bound async handlers and bumping `generation`.
    pub fn set_enabled(&self, name: &str, enabled: bool) -> bool {
        if let Some(mut entry) = self.tools.get_mut(name) {
            if entry.definition.enabled != enabled {
                entry.definition.enabled = enabled;
                self.generation.fetch_add(1, Ordering::Release);
            }
            return true;
        }
        false
    }

    /// Removes all dynamic `mcp.*` tools belonging to `server_name` and bumps `generation`.
    pub fn unregister_mcp_server(&self, server_name: &str) -> usize {
        let keys: Vec<String> = self
            .tools
            .iter()
            .filter(|e| {
                e.definition.is_mcp && e.definition.mcp_server.as_deref() == Some(server_name)
            })
            .map(|e| e.key().clone())
            .collect();
        let count = keys.len();
        for key in keys {
            self.tools.remove(&key);
        }
        if count > 0 {
            self.generation.fetch_add(1, Ordering::Release);
        }
        count
    }

    pub fn get_definition(&self, name: &str) -> Option<ToolDefinition> {
        self.tools.get(name).map(|e| e.definition.clone())
    }

    pub fn list_definitions(&self) -> Vec<ToolDefinition> {
        let mut defs: Vec<ToolDefinition> =
            self.tools.iter().map(|e| e.definition.clone()).collect();
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        defs
    }

    pub fn to_ollama_tools(&self) -> Vec<Value> {
        self.to_ollama_tools_arc().as_ref().clone()
    }

    /// Returns the cached `Arc<Vec<Value>>` of enabled Ollama tool schemas, rebuilding on `generation` change.
    pub fn to_ollama_tools_arc(&self) -> Arc<Vec<Value>> {
        let gen = self.generation.load(Ordering::Acquire);
        // Fast path: return cached schema slice without cloning when generation matches.
        if gen > 0 {
            if let Ok(guard) = self.ollama_schema_cache.read() {
                if guard.0 == gen {
                    return Arc::clone(&guard.1);
                }
            }
        }
        let built: Arc<Vec<Value>> = Arc::new(
            self.list_definitions()
                .into_iter()
                .filter(|d| d.enabled)
                .map(|d| d.to_ollama_schema())
                .collect(),
        );
        if let Ok(mut guard) = self.ollama_schema_cache.write() {
            *guard = (gen, Arc::clone(&built));
        }
        built
    }

    /// Scans `skills_dir/*/manifest.json` and registers declared tools while keeping bound handlers.
    pub fn load_skill_manifests(&self, skills_dir: &Path) -> Result<usize, ToolRegistryError> {
        if !skills_dir.exists() {
            return Ok(0);
        }
        let mut loaded = 0usize;
        let entries = fs::read_dir(skills_dir)
            .map_err(|e| ToolRegistryError::ManifestError(e.to_string()))?;
        for entry in entries.flatten() {
            let manifest_path = entry.path().join("manifest.json");
            if !manifest_path.is_file() {
                continue;
            }
            let raw = fs::read_to_string(&manifest_path).map_err(|e| {
                ToolRegistryError::ManifestError(format!("{}: {e}", manifest_path.display()))
            })?;
            let manifest: SkillManifest = serde_json::from_str(&raw).map_err(|e| {
                ToolRegistryError::ManifestError(format!("{}: {e}", manifest_path.display()))
            })?;
            let category = category_from_name(&manifest.name);
            for t in &manifest.tools {
                let risk = parse_risk_tier(&t.risk_tier);
                let mut required = t.required.clone();
                if required.is_empty() {
                    required = t
                        .parameters
                        .iter()
                        .filter(|(_, p)| p.default.is_none())
                        .map(|(k, _)| k.clone())
                        .collect();
                    required.sort();
                }
                let def = ToolDefinition {
                    name: t.name.clone(),
                    description: t.description.clone(),
                    category,
                    execution_tier: t.execution_tier.clone(),
                    risk_tier: risk,
                    timeout_seconds: t.timeout,
                    requires_approval: t.requires_approval,
                    parameters: t.parameters.clone(),
                    required,
                    enabled: true,
                    is_mcp: false,
                    mcp_server: None,
                };
                // Preserve any already-bound runtime handler if manifest loads after bootstrap.
                let existing_handler = self.tools.get(&t.name).and_then(|e| e.handler.clone());
                self.register(def, existing_handler);
            }
            self.manifests.insert(manifest.name.clone(), manifest);
            loaded += 1;
        }
        Ok(loaded)
    }

    pub fn list_manifests(&self) -> Vec<SkillManifest> {
        let mut list: Vec<_> = self.manifests.iter().map(|e| e.value().clone()).collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    /// Returns V8.0 capability descriptors sorted by tool name for planner selection and inspection.
    pub fn list_capability_descriptors(&self) -> Vec<ToolCapabilityDescriptor> {
        let mut out: Vec<_> = self
            .tools
            .iter()
            .map(|e| e.value().definition.to_capability_descriptor())
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// Looks up `name`, checks `enabled`, validates arguments, and invokes the bound async handler.
    pub async fn dispatch(&self, name: &str, args: Value) -> Result<Value, ToolRegistryError> {
        let entry = self
            .tools
            .get(name)
            .ok_or_else(|| ToolRegistryError::UnregisteredTool(name.to_string()))?
            .clone();

        if !entry.definition.enabled {
            return Err(ToolRegistryError::DisabledTool(name.to_string()));
        }

        let validated = entry.definition.validate_arguments(&args)?;
        let handler = entry
            .handler
            .ok_or_else(|| ToolRegistryError::ExecutionFailed {
                tool: name.to_string(),
                message: "No execution handler bound for tool.".to_string(),
            })?;

        handler(validated).await
    }
}

fn category_from_name(name: &str) -> ToolCategory {
    match name.to_ascii_lowercase().as_str() {
        "windows" => ToolCategory::Windows,
        "files" => ToolCategory::Files,
        "terminal" => ToolCategory::Terminal,
        "docker" => ToolCategory::Docker,
        "git" => ToolCategory::Git,
        "vscode" => ToolCategory::Vscode,
        "monitoring" => ToolCategory::Monitoring,
        _ => ToolCategory::General,
    }
}

fn parse_risk_tier(raw: &str) -> RiskTier {
    match raw.trim().to_ascii_uppercase().as_str() {
        "LOW" | "SAFE" | "READ" => RiskTier::Low,
        "MEDIUM" | "LOCAL_REVERSIBLE" => RiskTier::Medium,
        "HIGH" | "SENSITIVE" | "HIGH_IMPACT" | "CRITICAL" | "DENIED" => RiskTier::High,
        _ => RiskTier::Medium,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn validates_schemas_and_loads_workspace_skill_manifests() {
        let reg = DefensiveToolRegistry::new();
        reg.register(
            ToolDefinition {
                name: "echo_msg".to_string(),
                description: "Echo a message".to_string(),
                category: ToolCategory::General,
                execution_tier: "tier1_native".to_string(),
                risk_tier: RiskTier::Low,
                timeout_seconds: 5.0,
                requires_approval: false,
                parameters: HashMap::from([(
                    "text".to_string(),
                    ToolParameterSpec {
                        param_type: "string".to_string(),
                        description: "Input text".to_string(),
                        default: None,
                        enum_values: None,
                        items: None,
                    },
                )]),
                required: vec!["text".to_string()],
                enabled: true,
                is_mcp: false,
                mcp_server: None,
            },
            Some(Arc::new(|args| Box::pin(async move { Ok(args) }))),
        );

        assert!(reg.dispatch("missing_tool", json!({})).await.is_err());
        assert!(reg.dispatch("echo_msg", json!({})).await.is_err());
        assert!(reg
            .dispatch("echo_msg", json!({"text": 123}))
            .await
            .is_err());
        let ok = reg
            .dispatch("echo_msg", json!({"text": "hello"}))
            .await
            .unwrap();
        assert_eq!(ok["text"], "hello");

        let manifest_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("skills");
        let count = reg.load_skill_manifests(&manifest_root).unwrap();
        assert!(count >= 7, "expected workspace skill manifests");
        assert!(reg.get_definition("docker_list_containers").is_some());
        assert!(reg.get_definition("open_application").is_some());

        let initial_len = reg.to_ollama_tools().len();
        assert!(initial_len >= 2);
        assert!(reg.unregister("echo_msg"));
        assert_eq!(reg.to_ollama_tools().len(), initial_len - 1);
    }
}
