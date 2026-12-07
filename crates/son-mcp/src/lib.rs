//! Model Context Protocol (MCP) client host and tool bridge (`son-mcp`).
//!
//! Connects configured MCP servers (`config`), tracks their 9-state lifecycle (`lifecycle`),
//! validates and namespaces discovered tool JSON schemas (`schema`), and registers fenced,
//! policy-gated MCP tool handlers into `DefensiveToolRegistry` + `SecurityPolicyEngine` (`manager`).

pub mod config;
pub mod lifecycle;
pub mod manager;
pub mod schema;

pub use config::{MCPConfigManager, MCPServerConfig, TransportType, SAFE_CHILD_ENV_VARS};
pub use lifecycle::{MCPServerStatus, ServerLifecycleState, ServerLifecycleTracker};
pub use manager::{MCPManager, McpError};
pub use schema::{
    make_namespaced_tool_name, parse_namespaced_tool_name, validate_mcp_input_schema,
    MAX_SCHEMA_DEPTH,
};
