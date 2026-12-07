//! MCP server configuration persistence, validation, and child environment sanitization.
//!
//! Role in SON: Loaded by `MCPManager` from `config/mcp_servers.json` to configure
//! `stdio` subprocesses and remote `streamable_http` / `sse` MCP servers.
//! Invariants:
//! - Server IDs must be non-empty ASCII alphanumeric/underscore/hyphen strings.
//! - `build_sanitized_env` exposes only `SAFE_CHILD_ENV_VARS` plus explicit `environment_refs`
//!   so host API keys and ambient secrets do not leak into third-party stdio MCP children.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// Standard allowlisted environment variables safe to propagate to stdio child MCP servers.
pub const SAFE_CHILD_ENV_VARS: &[&str] = &[
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "WINDIR",
    "TEMP",
    "TMP",
    "LOCALAPPDATA",
    "APPDATA",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "COMSPEC",
    "PYTHONPATH",
    "NODE_PATH",
    "LANG",
    "LC_ALL",
];

/// Wire transport used to connect to an external MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportType {
    Stdio,
    StreamableHttp,
    Sse,
}

/// Configuration record for a single MCP server entry in `config/mcp_servers.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MCPServerConfig {
    pub id: String,
    pub name: String,
    pub transport: TransportType,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub working_directory: Option<String>,
    #[serde(default)]
    pub environment_refs: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub credential_ref: Option<String>,
    #[serde(default = "default_startup_timeout")]
    pub startup_timeout: f64,
    #[serde(default = "default_request_timeout")]
    pub request_timeout: f64,
    #[serde(default = "default_reconnect_attempts")]
    pub max_reconnect_attempts: u32,
    #[serde(default = "default_backoff_base")]
    pub reconnect_backoff_base: f64,
    #[serde(default)]
    pub risk_overrides: HashMap<String, String>,
}

fn default_true() -> bool {
    true
}

fn default_startup_timeout() -> f64 {
    15.0
}

fn default_request_timeout() -> f64 {
    30.0
}

fn default_reconnect_attempts() -> u32 {
    3
}

fn default_backoff_base() -> f64 {
    1.5
}

impl MCPServerConfig {
    /// Validates server ID characters and transport-specific required fields (`command` or `url`).
    pub fn validate(&self) -> Result<(), String> {
        let clean_id = self.id.trim();
        if clean_id.is_empty()
            || !clean_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        {
            return Err(format!("Invalid MCP server ID '{}'", self.id));
        }

        match self.transport {
            TransportType::Stdio => {
                if self.command.as_deref().is_none_or(|c| c.trim().is_empty()) {
                    return Err("stdio transport requires a non-empty command".to_string());
                }
            }
            TransportType::StreamableHttp | TransportType::Sse => {
                let u = self.url.as_deref().unwrap_or_default();
                if !(u.starts_with("http://") || u.starts_with("https://")) {
                    return Err("remote MCP transport requires http:// or https:// url".to_string());
                }
            }
        }
        Ok(())
    }

    /// Build a strictly allowlisted child process environment map without ambient secrets.
    pub fn build_sanitized_env(&self) -> BTreeMap<String, String> {
        let mut env_map = BTreeMap::new();
        for key in SAFE_CHILD_ENV_VARS {
            if let Ok(val) = std::env::var(key) {
                env_map.insert((*key).to_string(), val);
            }
        }
        for extra in &self.environment_refs {
            let trimmed = extra.trim();
            if !trimmed.is_empty() {
                if let Ok(val) = std::env::var(trimmed) {
                    env_map.insert(trimmed.to_string(), val);
                }
            }
        }
        env_map
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct ConfigFilePayload {
    version: String,
    servers: Vec<MCPServerConfig>,
}

/// Persists and validates `config/mcp_servers.json`.
#[derive(Debug, Clone)]
pub struct MCPConfigManager {
    config_path: PathBuf,
    servers: BTreeMap<String, MCPServerConfig>,
}

impl MCPConfigManager {
    pub fn load(config_path: impl AsRef<Path>) -> Self {
        let path = config_path.as_ref().to_path_buf();
        let mut mgr = Self {
            config_path: path,
            servers: BTreeMap::new(),
        };
        mgr.reload();
        mgr
    }

    /// Reloads `config/mcp_servers.json`, silently skipping malformed or invalid server entries.
    pub fn reload(&mut self) {
        let Ok(raw) = fs::read_to_string(&self.config_path) else {
            self.servers.clear();
            return;
        };
        if let Ok(parsed) = serde_json::from_str::<ConfigFilePayload>(&raw) {
            self.servers.clear();
            for s in parsed.servers {
                if s.validate().is_ok() {
                    self.servers.insert(s.id.clone(), s);
                }
            }
        }
    }

    /// Persists the current in-memory server map to `config/mcp_servers.json`.
    pub fn save(&self) -> std::io::Result<()> {
        if let Some(parent) = self.config_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let payload = ConfigFilePayload {
            version: "1.0".to_string(),
            servers: self.servers.values().cloned().collect(),
        };
        let raw = serde_json::to_string_pretty(&payload)?;
        fs::write(&self.config_path, raw)
    }

    pub fn list(&self) -> Vec<MCPServerConfig> {
        self.servers.values().cloned().collect()
    }

    pub fn get(&self, id: &str) -> Option<&MCPServerConfig> {
        self.servers.get(id)
    }

    pub fn upsert(&mut self, cfg: MCPServerConfig) -> Result<(), String> {
        cfg.validate()?;
        self.servers.insert(cfg.id.clone(), cfg);
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> bool {
        self.servers.remove(id).is_some()
    }
}
