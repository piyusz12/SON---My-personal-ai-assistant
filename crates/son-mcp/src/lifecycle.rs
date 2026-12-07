//! Per-server MCP lifecycle state machine, exponential backoff, and status snapshots.
//!
//! Role in SON: Maintained inside `MCPManager::trackers` and exposed via `mcp_status` IPC
//! to report server health, connected uptime, reconnect counts, and discovered tool names.
//! Invariants:
//! - Transitioning to `ServerLifecycleState::Ready` resets `reconnect_attempts` and clears `last_error`.
//! - `compute_backoff_secs` caps exponential backoff at `60.25` seconds.

use crate::config::{MCPServerConfig, TransportType};
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// Exact 9-state lifecycle state machine preserved from `core/mcp/models.py`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ServerLifecycleState {
    Disabled,
    Disconnected,
    Connecting,
    Connected,
    DiscoveringTools,
    Ready,
    Reconnecting,
    Error,
    Stopping,
}

/// Serializable MCP server status snapshot returned by `MCPManager::list_statuses`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MCPServerStatus {
    pub server_id: String,
    pub server_name: String,
    pub transport: TransportType,
    pub state: ServerLifecycleState,
    pub available_tool_count: usize,
    pub last_error: Option<String>,
    pub connection_duration_secs: f64,
    pub reconnection_count: u32,
    pub tools: Vec<String>,
}

/// Mutable lifecycle state and connection metadata for a single configured MCP server.
#[derive(Debug, Clone)]
pub struct ServerLifecycleTracker {
    pub config: MCPServerConfig,
    pub state: ServerLifecycleState,
    pub last_connected_at: Option<Instant>,
    pub last_error: Option<String>,
    pub reconnect_attempts: u32,
    pub registered_tool_names: Vec<String>,
}

impl ServerLifecycleTracker {
    pub fn new(config: MCPServerConfig) -> Self {
        let initial = if config.enabled {
            ServerLifecycleState::Disconnected
        } else {
            ServerLifecycleState::Disabled
        };
        Self {
            config,
            state: initial,
            last_connected_at: None,
            last_error: None,
            reconnect_attempts: 0,
            registered_tool_names: Vec::new(),
        }
    }

    /// Updates lifecycle state, recording errors and resetting backoff counters on `Ready`.
    pub fn transition(&mut self, next: ServerLifecycleState, error: Option<String>) {
        self.state = next;
        if let Some(err) = error {
            self.last_error = Some(err);
        }
        if next == ServerLifecycleState::Ready {
            self.last_connected_at = Some(Instant::now());
            self.reconnect_attempts = 0;
            self.last_error = None;
        }
    }

    /// Computes capped exponential reconnect backoff in seconds (`base^attempts`, max 60s + 0.25s jitter).
    pub fn compute_backoff_secs(&self) -> f64 {
        let exp = self
            .config
            .reconnect_backoff_base
            .powi(self.reconnect_attempts as i32);
        exp.min(60.0) + 0.25
    }

    /// Returns `true` if the server is enabled and below `max_reconnect_attempts`.
    pub fn can_reconnect(&self) -> bool {
        self.config.enabled && self.reconnect_attempts < self.config.max_reconnect_attempts
    }

    pub fn status_snapshot(&self) -> MCPServerStatus {
        let duration = match (self.state, self.last_connected_at) {
            (ServerLifecycleState::Connected | ServerLifecycleState::Ready, Some(ts)) => {
                ts.elapsed().as_secs_f64()
            }
            _ => 0.0,
        };
        MCPServerStatus {
            server_id: self.config.id.clone(),
            server_name: self.config.name.clone(),
            transport: self.config.transport,
            state: self.state,
            available_tool_count: self.registered_tool_names.len(),
            last_error: self.last_error.clone(),
            connection_duration_secs: duration,
            reconnection_count: self.reconnect_attempts,
            tools: self.registered_tool_names.clone(),
        }
    }
}
