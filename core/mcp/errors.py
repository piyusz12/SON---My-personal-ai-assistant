# core/mcp/errors.py — Model Context Protocol (MCP) Exception Hierarchy
"""
Defines structured exceptions for MCP client connections, schema conversions,
subprocess management, and tool executions in SON V3.
"""


class MCPError(Exception):
    """Base exception for all MCP-related errors."""
    pass


class MCPConnectionError(MCPError):
    """Raised when an MCP client fails to connect or handshake with a server."""
    pass


class MCPTimeoutError(MCPError):
    """Raised when an MCP connection, startup, or tool invocation exceeds its timeout."""
    pass


class MCPProtocolError(MCPError):
    """Raised when an MCP server violates the protocol or sends invalid JSON-RPC."""
    pass


class MCPSchemaError(MCPError):
    """Raised when an MCP tool schema is invalid, recursive, malformed, or unsupported."""
    pass


class MCPToolExecutionError(MCPError):
    """Raised when an MCP tool execution fails or returns an error result."""
    pass


class MCPSecurityError(MCPError):
    """Raised when an MCP operation violates security boundaries, path allowlists, or SSRF guards."""
    pass


class MCPServerCrashError(MCPError):
    """Raised when an MCP stdio subprocess crashes or terminates unexpectedly."""
    pass


class MCPReconnectionExhaustedError(MCPError):
    """Raised when maximum retry attempts to reconnect to an MCP server are exhausted."""
    pass
