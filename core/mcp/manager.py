# core/mcp/manager.py — Central Asynchronous MCP Subsystem Manager
"""
Central orchestration and lifecycle manager for all connected MCP servers in SON V3.
Maintains active connections, discovers tools, handles reconnection policies,
isolates server failures, and dispatches tool executions with zero impact on other servers.
"""
import asyncio
import logging
import time
from typing import Any, Dict, List, Optional, Union

from core.mcp.client import MCPClient
from core.mcp.config import MCPConfigManager, mcp_config
from core.mcp.errors import (
    MCPConnectionError,
    MCPError,
    MCPReconnectionExhaustedError,
    MCPServerCrashError,
    MCPTimeoutError,
)
from core.mcp.lifecycle import ServerLifecycleTracker
from core.mcp.models import (
    MCPServerConfig,
    MCPServerStatus,
    MCPToolCallResult,
    MCPToolDefinition,
    ServerLifecycleState,
)
from core.mcp.tool_adapter import MCPToolAdapter
from core.security.audit_logger import audit_logger

logger = logging.getLogger(__name__)


class MCPManager:
    """
    Asynchronous Master Controller for Model Context Protocol (MCP) servers.
    Enforces isolation, failure tolerance, and zero-trust tool execution.
    """

    def __init__(
        self,
        config_mgr: Optional[MCPConfigManager] = None,
        config_manager: Optional[MCPConfigManager] = None,
    ):
        self.config_mgr = config_manager or config_mgr or mcp_config
        self.adapter = MCPToolAdapter(manager=self)
        self._clients: Dict[str, MCPClient] = {}
        self._trackers: Dict[str, ServerLifecycleTracker] = {}
        self._locks: Dict[str, asyncio.Lock] = {}
        self._global_lock = asyncio.Lock()
        self._initialized = False

    @property
    def config_manager(self) -> MCPConfigManager:
        return self.config_mgr

    def _get_server_lock(self, server_id: str) -> asyncio.Lock:
        clean_id = server_id.lower()
        if clean_id not in self._locks:
            self._locks[clean_id] = asyncio.Lock()
        return self._locks[clean_id]

    def _get_tracker(self, config_or_id: Union[MCPServerConfig, str]) -> ServerLifecycleTracker:
        if isinstance(config_or_id, str):
            clean_id = config_or_id.lower()
            if clean_id not in self._trackers:
                cfg = self.config_mgr.get_server(clean_id) or MCPServerConfig(
                    id=clean_id,
                    name=clean_id,
                    transport=TransportType.STDIO,
                )
                self._trackers[clean_id] = ServerLifecycleTracker(cfg)
            return self._trackers[clean_id]

        clean_id = config_or_id.id.lower()
        if clean_id not in self._trackers:
            self._trackers[clean_id] = ServerLifecycleTracker(config_or_id)
        return self._trackers[clean_id]

    async def initialize(self):
        """Discover and auto-connect all enabled MCP servers on startup."""
        if self._initialized:
            return

        async with self._global_lock:
            self.config_mgr.load()
            enabled_servers = self.config_mgr.list_servers(enabled_only=True)
            logger.info(f"[MCPManager] Initializing {len(enabled_servers)} enabled MCP server(s)...")

            # Connect to servers concurrently without letting one failure abort the rest
            tasks = [self.connect_server(cfg.id) for cfg in enabled_servers]
            if tasks:
                results = await asyncio.gather(*tasks, return_exceptions=True)
                for cfg, res in zip(enabled_servers, results):
                    if isinstance(res, Exception):
                        logger.error(f"[MCPManager] Auto-connect failed for '{cfg.id}': {res}")

            self._initialized = True

    async def connect_server(self, server_id: str) -> bool:
        """
        Connect to a specific configured MCP server, discover tools,
        and register them into the DefensiveToolRegistry.
        """
        cfg = self.config_mgr.get_server(server_id)
        if not cfg:
            logger.error(f"[MCPManager] Server '{server_id}' not found in configuration.")
            return False

        if not cfg.enabled:
            logger.info(f"[MCPManager] Server '{server_id}' is disabled.")
            return False

        lock = self._get_server_lock(cfg.id)
        async with lock:
            tracker = self._get_tracker(cfg)
            if tracker.state in (ServerLifecycleState.CONNECTED, ServerLifecycleState.READY):
                return True

            tracker.set_state(ServerLifecycleState.CONNECTING)
            audit_logger.log_event(
                event_type="MCP_SERVER_CONNECT_STARTED",
                tool_name="mcp_manager",
                status="STARTING",
                details={"server_id": cfg.id, "transport": cfg.transport.value},
            )

            # Build safe environment for stdio
            env = self.config_mgr.build_child_env(cfg) if cfg.transport.value == "stdio" else None

            client = MCPClient(cfg, env=env)
            self._clients[cfg.id] = client

            try:
                # 1. Connect and initialize handshake
                await client.connect()
                tracker.set_state(ServerLifecycleState.CONNECTED)

                # 2. Discover tools
                tracker.set_state(ServerLifecycleState.DISCOVERING_TOOLS)
                raw_tools = await client.list_tools()
                logger.info(f"[MCPManager] Server '{cfg.id}' exposed {len(raw_tools)} tool(s).")

                # 3. Adapt and register each tool
                registered_names = []
                for rt in raw_tools:
                    tool_def = self.adapter.adapt_and_register(cfg, rt)
                    if tool_def:
                        registered_names.append(tool_def.namespaced_name)

                tracker.tools_count = len(registered_names)
                tracker.registered_tool_names = registered_names
                tracker.set_state(ServerLifecycleState.READY)

                audit_logger.log_event(
                    event_type="MCP_SERVER_CONNECTED",
                    tool_name="mcp_manager",
                    status="SUCCESS",
                    details={"server_id": cfg.id, "tools_count": len(registered_names)},
                )
                return True

            except Exception as e:
                err_msg = str(e)
                logger.error(f"[MCPManager] Failed to connect to server '{cfg.id}': {err_msg}")
                tracker.reconnect_attempts += 1
                tracker.set_state(ServerLifecycleState.ERROR, error=err_msg)
                await client.disconnect()
                self._clients.pop(cfg.id, None)

                audit_logger.log_event(
                    event_type="MCP_SERVER_CONNECTION_FAILED",
                    tool_name="mcp_manager",
                    status="FAILED",
                    details={"server_id": cfg.id, "error": err_msg},
                )
                return False

    async def disconnect_server(self, server_id: str) -> bool:
        """Disconnect from an active MCP server and clean up resources."""
        clean_id = server_id.lower()
        lock = self._get_server_lock(clean_id)
        async with lock:
            client = self._clients.pop(clean_id, None)
            cfg = self.config_mgr.get_server(clean_id)
            if cfg:
                tracker = self._get_tracker(cfg)
                tracker.set_state(ServerLifecycleState.STOPPING)
                if client:
                    await client.disconnect()
                tracker.set_state(ServerLifecycleState.DISCONNECTED)

            audit_logger.log_event(
                event_type="MCP_SERVER_DISCONNECTED",
                tool_name="mcp_manager",
                status="DISCONNECTED",
                details={"server_id": clean_id},
            )
            return True

    async def invoke_tool(self, server_id: str, tool_name: str, arguments: Dict[str, Any]) -> MCPToolCallResult:
        """
        Execute an MCP tool on the target server.
        Handles auto-reconnection if the server disconnected or crashed.
        """
        clean_id = server_id.lower()
        client = self._clients.get(clean_id)

        # 1. Reconnect if disconnected but enabled
        if not client or not client.is_connected:
            cfg = self.config_mgr.get_server(clean_id)
            if not cfg or not cfg.enabled:
                return MCPToolCallResult(
                    success=False,
                    server_id=clean_id,
                    tool_name=tool_name,
                    error=f"MCP Server '{clean_id}' is not connected or is disabled.",
                    is_error=True,
                )

            logger.info(f"[MCPManager] Server '{clean_id}' not connected; attempting reconnect before tool call...")
            connected = await self.connect_server(clean_id)
            if not connected:
                return MCPToolCallResult(
                    success=False,
                    server_id=clean_id,
                    tool_name=tool_name,
                    error=f"MCP Server '{clean_id}' could not be reconnected.",
                    is_error=True,
                )
            client = self._clients.get(clean_id)

        if not client:
            return MCPToolCallResult(
                success=False,
                server_id=clean_id,
                tool_name=tool_name,
                error=f"Client session missing for '{clean_id}'.",
                is_error=True,
            )

        # 2. Invoke tool
        try:
            res = await client.call_tool(tool_name, arguments)
            return res
        except Exception as e:
            logger.error(f"[MCPManager] Error invoking tool '{tool_name}' on '{clean_id}': {e}")
            return MCPToolCallResult(
                success=False,
                server_id=clean_id,
                tool_name=tool_name,
                error=str(e),
                is_error=True,
            )

    async def get_server_status(self, server_id: str) -> Optional[MCPServerStatus]:
        """Get live status snapshot for a server."""
        cfg = self.config_mgr.get_server(server_id)
        if not cfg:
            return None
        tracker = self._get_tracker(cfg)
        return tracker.get_status_snapshot()

    def get_all_statuses(self) -> List[MCPServerStatus]:
        """Retrieve status snapshots for all configured servers."""
        configs = self.config_mgr.list_servers()
        statuses = []
        for cfg in configs:
            tracker = self._get_tracker(cfg)
            statuses.append(tracker.get_status_snapshot())
        return statuses

    def get_server_statuses(self) -> Dict[str, MCPServerStatus]:
        """Retrieve dict of server_id -> MCPServerStatus for easy lookup."""
        return {s.server_id: s for s in self.get_all_statuses()}

    def get_discovered_tools(self) -> List[str]:
        """Retrieve list of all active registered tool names across servers."""
        tools = []
        for t in self._trackers.values():
            tools.extend(t.registered_tool_names)
        return tools

    async def shutdown(self):
        """Disconnect all connected servers on application shutdown."""
        logger.info("[MCPManager] Shutting down all MCP server connections...")
        async with self._global_lock:
            tasks = [self.disconnect_server(sid) for sid in list(self._clients.keys())]
            if tasks:
                await asyncio.gather(*tasks, return_exceptions=True)
            self._initialized = False


# Global MCPManager singleton
mcp_manager = MCPManager()
