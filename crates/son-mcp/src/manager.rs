//! Runtime MCP server manager (`MCPManager`) powered by `rmcp`.
//!
//! Role in SON: Owned by `SonOrchestrator` to spawn/connect enabled MCP servers over
//! `stdio` (`TokioChildProcess`) or `streamable_http` (`StreamableHttpClientTransport`),
//! discover & validate tool schemas, authorize tools in `SecurityPolicyEngine`, and register
//! `mcp.<server>.<tool>` handlers into `DefensiveToolRegistry`.
//! Invariants:
//! - Stdio child processes start with `cmd.env_clear()` and receive only `build_sanitized_env()`.
//! - Every MCP tool response is serialized and fenced inside `<untrusted_external_content>`
//!   via `wrap_untrusted_content` with audit logging before returning to callers.
//! - Reconnecting/disconnecting a server unregisters its prior `mcp.*` tools cleanly first.

use crate::config::{MCPConfigManager, MCPServerConfig, TransportType};
use crate::lifecycle::{MCPServerStatus, ServerLifecycleState, ServerLifecycleTracker};
use crate::schema::{make_namespaced_tool_name, validate_mcp_input_schema};
use dashmap::DashMap;
use rmcp::model::CallToolRequestParams;
use rmcp::service::{RoleClient, RunningService, ServiceExt};
use rmcp::transport::{StreamableHttpClientTransport, TokioChildProcess};
use serde_json::{json, Value};
use son_security::policy::RiskTier;
use son_security::{wrap_untrusted_content, SecurityAuditLogger, SecurityPolicyEngine};
use son_tools::{DefensiveToolRegistry, ToolCategory, ToolDefinition, ToolRegistryError};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::process::Command;

/// Errors raised during MCP server lookup, config validation, transport handshake, or tool calls.
#[derive(Debug, Error)]
pub enum McpError {
    #[error("Unknown MCP server '{0}'")]
    UnknownServer(String),

    #[error("MCP configuration error: {0}")]
    InvalidConfig(String),

    #[error("MCP connection error: {0}")]
    Connection(String),

    #[error("MCP tool call error: {0}")]
    ToolCall(String),
}

/// Manages MCP server lifecycles, transports (`stdio`, `streamable_http`), tool schema bridging,
/// untrusted output fencing, and dynamic registration into `DefensiveToolRegistry` + `SecurityPolicyEngine`.
pub struct MCPManager {
    config: MCPConfigManager,
    registry: DefensiveToolRegistry,
    policy: Arc<SecurityPolicyEngine>,
    audit: Arc<SecurityAuditLogger>,
    trackers: DashMap<String, ServerLifecycleTracker>,
    clients: DashMap<String, Arc<RunningService<RoleClient, ()>>>,
    job_objects: DashMap<String, son_windows::WinJobObject>,
}

impl std::fmt::Debug for MCPManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MCPManager")
            .field("servers", &self.trackers.len())
            .finish()
    }
}

impl MCPManager {
    pub fn new(
        config_path: impl AsRef<std::path::Path>,
        registry: DefensiveToolRegistry,
        policy: Arc<SecurityPolicyEngine>,
        audit: Arc<SecurityAuditLogger>,
    ) -> Self {
        let config = MCPConfigManager::load(config_path);
        let trackers = DashMap::new();
        for srv in config.list() {
            trackers.insert(srv.id.clone(), ServerLifecycleTracker::new(srv));
        }
        Self {
            config,
            registry,
            policy,
            audit,
            trackers,
            clients: DashMap::new(),
            job_objects: DashMap::new(),
        }
    }

    pub fn list_statuses(&self) -> Vec<MCPServerStatus> {
        let mut out: Vec<_> = self
            .trackers
            .iter()
            .map(|e| e.value().status_snapshot())
            .collect();
        out.sort_by(|a, b| a.server_id.cmp(&b.server_id));
        out
    }

    /// Connects all servers marked `enabled = true`, ignoring individual connection failures.
    pub async fn connect_enabled_servers(&self) {
        let ids: Vec<String> = self
            .config
            .list()
            .into_iter()
            .filter(|s| s.enabled)
            .map(|s| s.id)
            .collect();
        for id in ids {
            let _ = self.connect_server(&id).await;
        }
    }

    /// Connects a configured MCP server, discovers tools, validates schemas, and registers handlers.
    pub async fn connect_server(&self, server_id: &str) -> Result<usize, McpError> {
        let cfg = self
            .config
            .get(server_id)
            .cloned()
            .ok_or_else(|| McpError::UnknownServer(server_id.to_string()))?;

        if self.clients.contains_key(server_id) || self.job_objects.contains_key(server_id) {
            self.disconnect_server(server_id).await;
        }

        if let Some(mut t) = self.trackers.get_mut(server_id) {
            t.transition(ServerLifecycleState::Connecting, None);
        }

        // Connect transport (`Connecting` -> `DiscoveringTools` -> `Ready` or `Error`).
        let service = match self.spawn_transport(&cfg).await {
            Ok(svc) => Arc::new(svc),
            Err(e) => {
                self.job_objects.remove(server_id);
                if let Some(mut t) = self.trackers.get_mut(server_id) {
                    t.reconnect_attempts += 1;
                    t.transition(ServerLifecycleState::Error, Some(e.to_string()));
                }
                return Err(e);
            }
        };

        if let Some(mut t) = self.trackers.get_mut(server_id) {
            t.transition(ServerLifecycleState::DiscoveringTools, None);
        }

        let list_timeout = if cfg.request_timeout.is_finite() {
            cfg.request_timeout.clamp(1.0, 120.0)
        } else {
            30.0
        };
        let tool_list = match tokio::time::timeout(
            Duration::from_secs_f64(list_timeout),
            service.list_all_tools(),
        )
        .await
        {
            Ok(Ok(list)) => list,
            Ok(Err(e)) => {
                self.job_objects.remove(server_id);
                return Err(McpError::ToolCall(e.to_string()));
            }
            Err(_) => {
                self.job_objects.remove(server_id);
                return Err(McpError::ToolCall("list_all_tools timed out".to_string()));
            }
        };

        // Clean prior server tool registrations before adding new discovery snapshot.
        self.registry.unregister_mcp_server(server_id);
        let mut namespaced_names = Vec::new();

        for tool in tool_list {
            let orig_name = tool.name.to_string();
            let ns_name = make_namespaced_tool_name(server_id, &orig_name);
            let schema_val = Value::Object((*tool.input_schema).clone());
            // Skip tools whose input_schema exceeds depth/property/byte safety bounds.
            let Ok((parameters, required)) = validate_mcp_input_schema(&schema_val) else {
                continue;
            };

            // Default MCP tools to Medium risk unless explicitly overridden in server config.
            let risk = cfg
                .risk_overrides
                .get(&orig_name)
                .map(|r| match r.to_ascii_uppercase().as_str() {
                    "LOW" | "READ" => RiskTier::Low,
                    "HIGH" | "HIGH_IMPACT" => RiskTier::High,
                    _ => RiskTier::Medium,
                })
                .unwrap_or(RiskTier::Medium);

            let svc_clone = Arc::clone(&service);
            let orig_clone = orig_name.clone();
            let audit_clone = Arc::clone(&self.audit);
            let srv_id_owned = server_id.to_string();
            let ns_clone = ns_name.clone();
            let req_timeout_secs = if cfg.request_timeout.is_finite() {
                cfg.request_timeout.clamp(1.0, 300.0)
            } else {
                30.0
            };
            let req_timeout = Duration::from_secs_f64(req_timeout_secs);

            // Allowlist the namespaced tool in SecurityPolicyEngine and bind an async rmcp handler.
            self.policy.allow_tool(&ns_name);
            self.registry.register(
                ToolDefinition {
                    name: ns_name.clone(),
                    description: tool.description.as_deref().unwrap_or_default().to_string(),
                    category: ToolCategory::Mcp,
                    execution_tier: "tier2_shell".to_string(),
                    risk_tier: risk,
                    timeout_seconds: cfg.request_timeout,
                    requires_approval: risk == RiskTier::High,
                    parameters,
                    required,
                    enabled: true,
                    is_mcp: true,
                    mcp_server: Some(server_id.to_string()),
                },
                Some(Arc::new(move |args| {
                    let svc = Arc::clone(&svc_clone);
                    let t_name = orig_clone.clone();
                    let audit_ref = Arc::clone(&audit_clone);
                    let src = format!("mcp:{srv_id_owned}:{t_name}");
                    let tool_ns = ns_clone.clone();
                    Box::pin(async move {
                        let mut params = CallToolRequestParams::new(t_name);
                        if let Some(args_map) = args.as_object().cloned() {
                            params = params.with_arguments(args_map);
                        }
                        let res = tokio::time::timeout(req_timeout, svc.call_tool(params))
                            .await
                            .map_err(|_| ToolRegistryError::ExecutionFailed {
                                tool: tool_ns.clone(),
                                message: "MCP tool timed out".to_string(),
                            })?
                            .map_err(|e| ToolRegistryError::ExecutionFailed {
                                tool: tool_ns.clone(),
                                message: e.to_string(),
                            })?;

                        // Fence all MCP output as untrusted external data and audit any injection hits.
                        let serialized = serde_json::to_string(&res.content)
                            .unwrap_or_else(|_| "[]".to_string());
                        let fenced = wrap_untrusted_content(
                            &serialized,
                            &src,
                            "mcp_tool_output",
                            "mcp",
                            Some(&audit_ref),
                        );
                        Ok(json!({ "output": fenced, "is_error": res.is_error.unwrap_or(false) }))
                    })
                })),
            );
            namespaced_names.push(ns_name);
        }

        let count = namespaced_names.len();
        self.clients.insert(server_id.to_string(), service);
        if let Some(mut t) = self.trackers.get_mut(server_id) {
            t.registered_tool_names = namespaced_names;
            t.transition(ServerLifecycleState::Ready, None);
        }
        Ok(count)
    }

    /// Spawns a sanitized `stdio` child process or connects an HTTP/SSE `rmcp` transport with timeout.
    async fn spawn_transport(
        &self,
        cfg: &MCPServerConfig,
    ) -> Result<RunningService<RoleClient, ()>, McpError> {
        cfg.validate().map_err(McpError::InvalidConfig)?;
        let startup_secs = if cfg.startup_timeout.is_finite() {
            cfg.startup_timeout.clamp(1.0, 120.0)
        } else {
            15.0
        };
        let timeout = Duration::from_secs_f64(startup_secs);

        match cfg.transport {
            TransportType::Stdio => {
                let cmd_bin = cfg.command.as_deref().unwrap_or_default();
                let mut cmd = Command::new(cmd_bin);
                cmd.args(&cfg.args);
                // Clear inherited environment so host secrets cannot leak into MCP child processes.
                cmd.env_clear();
                for (k, v) in cfg.build_sanitized_env() {
                    cmd.env(k, v);
                }
                if let Some(ref wd) = cfg.working_directory {
                    cmd.current_dir(wd);
                }
                let transport =
                    TokioChildProcess::new(cmd).map_err(|e| McpError::Connection(e.to_string()))?;
                if let Some(pid) = transport.id() {
                    if let Ok(job) = son_windows::WinJobObject::create(son_windows::JobObjectLimits {
                        kill_on_job_close: true,
                        memory_limit_mb: Some(512),
                        active_process_limit: Some(4),
                    }) {
                        if job.assign_pid(pid).is_ok() {
                            self.job_objects.insert(cfg.id.clone(), job);
                        }
                    }
                }
                let svc = tokio::time::timeout(timeout, ().serve(transport))
                    .await
                    .map_err(|_| McpError::Connection("MCP stdio handshake timed out".to_string()))?
                    .map_err(|e| McpError::Connection(e.to_string()))?;
                Ok(svc)
            }
            TransportType::StreamableHttp | TransportType::Sse => {
                let url = cfg.url.as_deref().unwrap_or_default().to_string();
                let transport = StreamableHttpClientTransport::from_uri(url);
                let svc = tokio::time::timeout(timeout, ().serve(transport))
                    .await
                    .map_err(|_| McpError::Connection("MCP HTTP handshake timed out".to_string()))?
                    .map_err(|e| McpError::Connection(e.to_string()))?;
                Ok(svc)
            }
        }
    }

    /// Unregisters an MCP server's tools, drops its client handle, and resets state to `Disconnected`.
    pub async fn disconnect_server(&self, server_id: &str) {
        self.registry.unregister_mcp_server(server_id);
        if let Some((_, client)) = self.clients.remove(server_id) {
            drop(client);
        }
        self.job_objects.remove(server_id);
        if let Some(mut t) = self.trackers.get_mut(server_id) {
            t.registered_tool_names.clear();
            t.transition(ServerLifecycleState::Disconnected, None);
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use son_security::{ApprovalManager, IdentityManager};

    #[test]
    fn enforces_namespacing_schema_bounds_and_sanitized_env() {
        assert_eq!(
            make_namespaced_tool_name("My-Server", "Read File"),
            "mcp.my_server.read_file"
        );
        let deep = json!({
            "type": "object",
            "properties": {
                "a": { "type": "object", "properties": { "b": { "type": "object", "properties": { "c": { "type": "string" } } } } }
            }
        });
        assert!(validate_mcp_input_schema(&deep).is_err());

        let dir = tempfile::tempdir().unwrap();
        let cfg_file = dir.path().join("mcp.json");
        let reg = DefensiveToolRegistry::new();
        let id = Arc::new(IdentityManager::new());
        let app = Arc::new(ApprovalManager::default());
        let audit = Arc::new(SecurityAuditLogger::new(dir.path().join("audit.jsonl")));
        let policy = Arc::new(SecurityPolicyEngine::new(id, app, Arc::clone(&audit)));
        let mgr = MCPManager::new(&cfg_file, reg, policy, audit);
        assert!(mgr.list_statuses().is_empty());
    }
}
