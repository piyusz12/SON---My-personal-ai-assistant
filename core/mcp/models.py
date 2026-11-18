# core/mcp/models.py — Data Models & Schemas for MCP Subsystem
"""
Data structures, lifecycle state enumerations, and Pydantic configuration models
for Model Context Protocol (MCP) servers and tools.
"""
from enum import Enum
from typing import Any, Dict, List, Optional
from pydantic import BaseModel, Field, field_validator


class TransportType(str, Enum):
    """Supported MCP transport protocols."""
    STDIO = "stdio"
    STREAMABLE_HTTP = "streamable_http"
    SSE = "sse"


class ServerLifecycleState(str, Enum):
    """Explicit lifecycle states of an MCP server."""
    DISABLED = "DISABLED"
    DISCONNECTED = "DISCONNECTED"
    CONNECTING = "CONNECTING"
    CONNECTED = "CONNECTED"
    DISCOVERING_TOOLS = "DISCOVERING_TOOLS"
    READY = "READY"
    RECONNECTING = "RECONNECTING"
    ERROR = "ERROR"
    STOPPING = "STOPPING"


class MCPServerConfig(BaseModel):
    """Configuration specification for an external MCP server."""
    id: str = Field(..., description="Unique alphanumeric identifier for the server")
    name: str = Field(..., description="Human-readable display name")
    transport: TransportType = Field(default=TransportType.STDIO, description="Transport type")
    enabled: bool = Field(default=True, description="Whether the server is enabled")
    command: Optional[str] = Field(default=None, description="Executable command for stdio")
    args: List[str] = Field(default_factory=list, description="Command line arguments for stdio")
    working_directory: Optional[str] = Field(default=None, description="Working directory for stdio")
    environment_refs: List[str] = Field(default_factory=list, description="Allowed environment variable keys")
    url: Optional[str] = Field(default=None, description="Remote URL for streamable_http or sse")
    credential_ref: Optional[str] = Field(default=None, description="Reference key for securely stored credential")
    startup_timeout: float = Field(default=15.0, ge=1.0, le=120.0, description="Process startup timeout (seconds)")
    request_timeout: float = Field(default=30.0, ge=1.0, le=300.0, description="Tool invocation timeout (seconds)")
    max_reconnect_attempts: int = Field(default=3, ge=0, le=10, description="Maximum retry reconnection attempts")
    reconnect_backoff_base: float = Field(default=1.5, ge=1.0, le=5.0, description="Exponential backoff base multiplier")
    risk_overrides: Dict[str, str] = Field(default_factory=dict, description="Custom risk tier overrides for tools")

    @field_validator("id")
    @classmethod
    def validate_server_id(cls, v: str) -> str:
        clean = v.strip().lower()
        if not clean:
            raise ValueError("Server ID cannot be empty.")
        import re
        if not re.match(r"^[a-z0-9_\-]+$", clean):
            raise ValueError(f"Server ID '{v}' must be alphanumeric with underscores or hyphens.")
        return clean

    @field_validator("url")
    @classmethod
    def validate_url_if_remote(cls, v: Optional[str], info) -> Optional[str]:
        transport = info.data.get("transport")
        if transport in (TransportType.STREAMABLE_HTTP, TransportType.SSE):
            if not v:
                raise ValueError("Remote transport requires a valid 'url'.")
            if not (v.startswith("http://") or v.startswith("https://")):
                raise ValueError("URL must start with http:// or https://")
        return v

    @field_validator("command")
    @classmethod
    def validate_command_if_stdio(cls, v: Optional[str], info) -> Optional[str]:
        transport = info.data.get("transport")
        if transport == TransportType.STDIO:
            if not v:
                raise ValueError("stdio transport requires a non-empty 'command' executable.")
        return v


class MCPToolDefinition(BaseModel):
    """Normalized metadata for a tool discovered from an MCP server."""
    server_id: str
    original_name: str
    namespaced_name: str
    description: str = ""
    input_schema: Dict[str, Any] = Field(default_factory=dict)
    risk_tier: str = "READ"  # READ, LOCAL_REVERSIBLE, HIGH_IMPACT, DENIED
    requires_approval: bool = False
    timeout_seconds: float = 30.0
    discovered_at: float = 0.0


class MCPServerStatus(BaseModel):
    """Live status snapshot of a managed MCP server."""
    server_id: str
    server_name: str
    transport: TransportType
    state: ServerLifecycleState
    available_tool_count: int = 0
    last_successful_connection: Optional[float] = None
    last_error: Optional[str] = None
    connection_duration: float = 0.0
    reconnection_count: int = 0
    tools: List[str] = Field(default_factory=list)


class MCPToolCallResult(BaseModel):
    """Outcome of invoking an MCP tool."""
    success: bool
    server_id: str
    tool_name: str
    output: Any = None
    error: Optional[str] = None
    duration_ms: float = 0.0
    is_error: bool = False
