# core/mcp/lifecycle.py — MCP Lifecycle Management & Reconnection Engine
"""
Controls server lifecycle states, exponential backoff with jitter,
health monitoring, and failure isolation for connected MCP servers.
"""
import asyncio
import logging
import random
import time
from typing import Dict, Optional

from core.mcp.models import (
    MCPServerConfig,
    MCPServerStatus,
    ServerLifecycleState,
)

logger = logging.getLogger(__name__)


class ServerLifecycleTracker:
    """Tracks state and backoff metrics for a single MCP server."""

    def __init__(self, config: MCPServerConfig):
        self.config = config
        self.state = ServerLifecycleState.DISABLED if not config.enabled else ServerLifecycleState.DISCONNECTED
        self.last_connected_at: Optional[float] = None
        self.last_error: Optional[str] = None
        self.reconnect_attempts = 0
        self.tools_count = 0
        self.registered_tool_names: list[str] = []

    def set_state(self, new_state: ServerLifecycleState, error: Optional[str] = None):
        """Transition server to a new lifecycle state."""
        prev = self.state
        self.state = new_state
        if error:
            self.last_error = error
        if new_state == ServerLifecycleState.READY:
            self.last_connected_at = time.time()
            self.reconnect_attempts = 0
            self.last_error = None
        logger.info(f"[MCPLifecycle] Server '{self.config.id}' transitioned from {prev.value} -> {new_state.value}")

    def transition_to(self, new_state: ServerLifecycleState, error: Optional[str] = None):
        """Alias for set_state."""
        self.set_state(new_state, error=error)

    def compute_backoff_delay(self) -> float:
        """Calculate exponential backoff delay with jitter."""
        base = self.config.reconnect_backoff_base
        delay = min(60.0, (base ** self.reconnect_attempts) + random.uniform(0.1, 0.5))
        return delay

    def can_reconnect(self) -> bool:
        """Verify whether further reconnection attempts are permitted."""
        if not self.config.enabled:
            return False
        return self.reconnect_attempts < self.config.max_reconnect_attempts

    def get_status_snapshot(self) -> MCPServerStatus:
        """Assemble an immutable snapshot of server status."""
        duration = 0.0
        if self.state in (ServerLifecycleState.CONNECTED, ServerLifecycleState.READY) and self.last_connected_at:
            duration = time.time() - self.last_connected_at

        return MCPServerStatus(
            server_id=self.config.id,
            server_name=self.config.name,
            transport=self.config.transport,
            state=self.state,
            available_tool_count=self.tools_count,
            last_successful_connection=self.last_connected_at,
            last_error=self.last_error,
            connection_duration=duration,
            reconnection_count=self.reconnect_attempts,
            tools=list(self.registered_tool_names),
        )
