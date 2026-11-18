# core/mcp/client.py — Asynchronous Model Context Protocol Client Wrapper
"""
Lightweight asynchronous MCP client built on the official MCP Python SDK.
Supports stdio subprocesses, Streamable HTTP, and legacy SSE transports with
structured timeouts, error normalization, and clean resource disposal.
"""
import asyncio
from contextlib import AsyncExitStack
import logging
import time
from typing import Any, Dict, List, Optional

from mcp import StdioServerParameters
from mcp.client.session import ClientSession
from mcp.client.stdio import stdio_client
from mcp.client.streamable_http import streamable_http_client
from mcp.client.sse import sse_client
from mcp.types import CallToolResult, Tool

from core.mcp.errors import (
    MCPConnectionError,
    MCPError,
    MCPProtocolError,
    MCPTimeoutError,
    MCPToolExecutionError,
)
from core.mcp.models import (
    MCPServerConfig,
    MCPToolCallResult,
    TransportType,
)

logger = logging.getLogger(__name__)


class MCPClient:
    """Asynchronous client connecting to an external Model Context Protocol server."""

    def __init__(self, config: MCPServerConfig, env: Optional[Dict[str, str]] = None):
        self.config = config
        self.env = env
        self.session: Optional[ClientSession] = None
        self._exit_stack: Optional[AsyncExitStack] = None
        self._connected = False
        self._server_info: Dict[str, Any] = {}
        self._capabilities: Dict[str, Any] = {}

    @property
    def is_connected(self) -> bool:
        return self._connected and self.session is not None

    @property
    def server_info(self) -> Dict[str, Any]:
        return dict(self._server_info)

    async def connect(self):
        """
        Establish connection to the MCP server based on its configured transport,
        initialize the session, and negotiate capabilities.
        """
        if self._connected:
            return

        logger.info(f"[MCPClient] Connecting to '{self.config.id}' via {self.config.transport.value}...")
        self._exit_stack = AsyncExitStack()

        try:
            # 1. Enter transport context manager
            if self.config.transport == TransportType.STDIO:
                if not self.config.command:
                    raise MCPConnectionError(f"Server '{self.config.id}' has no command configured for stdio transport.")

                server_params = StdioServerParameters(
                    command=self.config.command,
                    args=self.config.args,
                    env=self.env,
                    cwd=self.config.working_directory,
                )
                read_stream, write_stream = await self._exit_stack.enter_async_context(
                    stdio_client(server_params)
                )

            elif self.config.transport == TransportType.STREAMABLE_HTTP:
                if not self.config.url:
                    raise MCPConnectionError(f"Server '{self.config.id}' has no URL configured for streamable_http.")

                read_stream, write_stream = await self._exit_stack.enter_async_context(
                    streamable_http_client(self.config.url)
                )

            elif self.config.transport == TransportType.SSE:
                if not self.config.url:
                    raise MCPConnectionError(f"Server '{self.config.id}' has no URL configured for sse.")

                read_stream, write_stream = await self._exit_stack.enter_async_context(
                    sse_client(self.config.url)
                )

            else:
                raise MCPConnectionError(f"Unsupported transport '{self.config.transport}' for server '{self.config.id}'.")

            # 2. Enter ClientSession context manager
            session = await self._exit_stack.enter_async_context(
                ClientSession(read_stream, write_stream)
            )

            # 3. Initialize protocol with timeout
            async with asyncio.timeout(self.config.startup_timeout):
                init_res = await session.initialize()

            self.session = session
            self._connected = True

            # Record server info & capabilities
            if hasattr(session, "server_info") and session.server_info:
                self._server_info = {
                    "name": getattr(session.server_info, "name", "unknown"),
                    "version": getattr(session.server_info, "version", "unknown"),
                }
            if hasattr(session, "server_capabilities") and session.server_capabilities:
                self._capabilities = getattr(session.server_capabilities, "model_dump", lambda: {})()

            logger.info(f"[MCPClient] Successfully connected to '{self.config.id}' (Server: {self._server_info.get('name', 'ok')})")

        except TimeoutError:
            await self.disconnect()
            raise MCPTimeoutError(f"Connection to server '{self.config.id}' timed out after {self.config.startup_timeout}s.")
        except Exception as e:
            await self.disconnect()
            if isinstance(e, MCPError):
                raise
            raise MCPConnectionError(f"Failed to connect to MCP server '{self.config.id}': {e}") from e

    async def disconnect(self):
        """Cleanly close the MCP session, streams, and child subprocesses."""
        self._connected = False
        self.session = None
        if self._exit_stack:
            try:
                await self._exit_stack.aclose()
            except Exception as e:
                logger.debug(f"[MCPClient] Non-fatal error during disconnect cleanup for '{self.config.id}': {e}")
            finally:
                self._exit_stack = None
        logger.info(f"[MCPClient] Disconnected from server '{self.config.id}'.")

    async def list_tools(self) -> List[Tool]:
        """Discover tools exposed by the MCP server."""
        if not self.is_connected or not self.session:
            raise MCPConnectionError(f"Cannot list tools: client '{self.config.id}' is not connected.")

        try:
            async with asyncio.timeout(self.config.request_timeout):
                result = await self.session.list_tools()
                return list(result.tools)
        except TimeoutError:
            raise MCPTimeoutError(f"Listing tools for '{self.config.id}' timed out after {self.config.request_timeout}s.")
        except Exception as e:
            raise MCPProtocolError(f"Error listing tools from '{self.config.id}': {e}") from e

    async def call_tool(self, tool_name: str, arguments: Dict[str, Any]) -> MCPToolCallResult:
        """
        Invoke a remote tool on the MCP server with strict timeout and result normalization.
        """
        if not self.is_connected or not self.session:
            raise MCPConnectionError(f"Cannot invoke tool '{tool_name}': server '{self.config.id}' is not connected.")

        start_time = time.perf_counter()
        try:
            async with asyncio.timeout(self.config.request_timeout):
                res: CallToolResult = await self.session.call_tool(tool_name, arguments)

            duration_ms = (time.perf_counter() - start_time) * 1000

            # Extract output text from content blocks
            output_texts = []
            if hasattr(res, "content") and res.content:
                for block in res.content:
                    if hasattr(block, "text"):
                        output_texts.append(block.text)
                    elif isinstance(block, dict) and "text" in block:
                        output_texts.append(block["text"])
                    else:
                        output_texts.append(str(block))

            combined_output = "\n".join(output_texts) if output_texts else "Completed."
            is_err = getattr(res, "is_error", None) is True or getattr(res, "isError", None) is True

            return MCPToolCallResult(
                success=not is_err,
                server_id=self.config.id,
                tool_name=tool_name,
                output=combined_output,
                error=combined_output if is_err else None,
                duration_ms=duration_ms,
                is_error=is_err,
            )

        except TimeoutError:
            duration_ms = (time.perf_counter() - start_time) * 1000
            return MCPToolCallResult(
                success=False,
                server_id=self.config.id,
                tool_name=tool_name,
                error=f"Tool '{tool_name}' timed out after {self.config.request_timeout}s.",
                duration_ms=duration_ms,
                is_error=True,
            )
        except Exception as e:
            duration_ms = (time.perf_counter() - start_time) * 1000
            return MCPToolCallResult(
                success=False,
                server_id=self.config.id,
                tool_name=tool_name,
                error=f"Failed to execute tool '{tool_name}' on '{self.config.id}': {e}",
                duration_ms=duration_ms,
                is_error=True,
            )

    async def ping(self) -> bool:
        """Send a lightweight protocol ping to check connection health."""
        if not self.is_connected or not self.session:
            return False
        try:
            async with asyncio.timeout(3.0):
                await self.session.send_ping()
            return True
        except Exception:
            return False
