# core/mcp/__init__.py — Model Context Protocol (MCP) Subsystem
"""
MCP Subsystem for SON V3.
Enables discovery, lifecycle management, and secure zero-trust invocation of external
Model Context Protocol servers over stdio, streamable_http, and sse transports.
"""
from core.mcp.client import MCPClient
from core.mcp.config import MCPConfigManager, mcp_config
from core.mcp.errors import (
    MCPConnectionError,
    MCPError,
    MCPProtocolError,
    MCPSchemaError,
    MCPSecurityError,
    MCPServerCrashError,
    MCPTimeoutError,
    MCPToolExecutionError,
)
from core.mcp.lifecycle import ServerLifecycleTracker
from core.mcp.manager import MCPManager, mcp_manager
from core.mcp.models import (
    MCPServerConfig,
    MCPServerStatus,
    MCPToolCallResult,
    MCPToolDefinition,
    ServerLifecycleState,
    TransportType,
)
from core.mcp.schema_bridge import (
    SchemaBridge,
    make_namespaced_tool_name,
    parse_namespaced_tool_name,
)
from core.mcp.tool_adapter import MCPToolAdapter, classify_mcp_tool_risk

__all__ = [
    "MCPManager",
    "mcp_manager",
    "MCPClient",
    "MCPConfigManager",
    "mcp_config",
    "MCPServerConfig",
    "MCPServerStatus",
    "MCPToolDefinition",
    "MCPToolCallResult",
    "ServerLifecycleState",
    "TransportType",
    "SchemaBridge",
    "MCPToolAdapter",
    "make_namespaced_tool_name",
    "parse_namespaced_tool_name",
    "classify_mcp_tool_risk",
    "MCPError",
    "MCPConnectionError",
    "MCPTimeoutError",
    "MCPProtocolError",
    "MCPSchemaError",
    "MCPToolExecutionError",
    "MCPSecurityError",
    "MCPServerCrashError",
]
