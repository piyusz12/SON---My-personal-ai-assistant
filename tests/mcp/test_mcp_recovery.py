# tests/mcp/test_mcp_recovery.py — Tests for MCP Failure Isolation & Bounded Recovery
from unittest.mock import AsyncMock, MagicMock, patch
import pytest

from core.mcp.client import MCPClient
from core.mcp.errors import MCPConnectionError, MCPTimeoutError
from core.mcp.manager import MCPManager
from core.mcp.models import MCPServerConfig, ServerLifecycleState, TransportType
from mcp.types import Tool


@pytest.fixture
def mock_config_manager():
    mgr = MagicMock()
    s1 = MCPServerConfig(
        id="srv-alpha",
        name="Server Alpha (Failing)",
        transport=TransportType.STDIO,
        command="python",
        max_reconnect_attempts=3,
        reconnect_backoff_base=1.1,
    )
    s2 = MCPServerConfig(
        id="srv-beta",
        name="Server Beta (Healthy)",
        transport=TransportType.STDIO,
        command="python",
        max_reconnect_attempts=3,
        reconnect_backoff_base=1.1,
    )
    mgr.list_servers.return_value = [s1, s2]
    mgr.get_server.side_effect = lambda sid: s1 if sid == "srv-alpha" else (s2 if sid == "srv-beta" else None)
    return mgr


@pytest.mark.asyncio
async def test_server_crash_does_not_crash_manager(mock_config_manager):
    """A crashed or failing server must cleanly transition to ERROR without crashing the supervisor."""
    manager = MCPManager(config_manager=mock_config_manager)

    with patch.object(MCPClient, "connect", side_effect=MCPConnectionError("Subprocess terminated unexpectedly")):
        ok = await manager.connect_server("srv-alpha")
        assert ok is False
        status = await manager.get_server_status("srv-alpha")
        assert status.state == ServerLifecycleState.ERROR
        assert "Subprocess terminated unexpectedly" in (status.last_error or "")

        # Verify manager is still alive and can report status
        statuses = manager.get_server_statuses()
        assert "srv-alpha" in statuses
        assert statuses["srv-alpha"].state == ServerLifecycleState.ERROR


@pytest.mark.asyncio
async def test_bounded_reconnection_exhaustion(mock_config_manager):
    """When a server repeatedly fails, it must hit max_reconnect_attempts and stop attempting."""
    manager = MCPManager(config_manager=mock_config_manager)
    tracker = manager._get_tracker("srv-alpha")

    # Simulate connection attempts
    with patch.object(MCPClient, "connect", side_effect=MCPConnectionError("Connection refused")):
        for i in range(3):
            await manager.connect_server("srv-alpha")

        assert tracker.reconnect_attempts >= 3
        assert tracker.can_reconnect() is False
        assert tracker.state == ServerLifecycleState.ERROR


@pytest.mark.asyncio
async def test_failure_isolation_between_servers(mock_config_manager):
    """Failure in one server must not degrade or impact an independent healthy server."""
    manager = MCPManager(config_manager=mock_config_manager)

    # Make alpha fail, beta succeed
    async def mock_connect(self):
        if self.config.id == "srv-alpha":
            raise MCPConnectionError("Alpha process died")
        self._connected = True
        self.session = AsyncMock()

    with patch.object(MCPClient, "connect", new=mock_connect), \
         patch.object(MCPClient, "list_tools", return_value=[Tool(name="beta_tool", inputSchema={"type": "object"})]):

        ok_alpha = await manager.connect_server("srv-alpha")
        ok_beta = await manager.connect_server("srv-beta")

        assert ok_alpha is False
        assert ok_beta is True

        st_alpha = await manager.get_server_status("srv-alpha")
        st_beta = await manager.get_server_status("srv-beta")

        assert st_alpha.state == ServerLifecycleState.ERROR
        assert st_beta.state == ServerLifecycleState.READY

        # Alpha failed, but beta is ready and discoverable
        assert "mcp.srv_beta.beta_tool" in manager.get_discovered_tools()


@pytest.mark.asyncio
async def test_destructive_operation_not_blindly_retried(mock_config_manager):
    """Non-idempotent or high-impact MCP tool execution failures must fail fast without blind auto-retries."""
    manager = MCPManager(config_manager=mock_config_manager)

    # Connect beta server
    client_mock = AsyncMock()
    client_mock.is_connected = True
    client_mock.call_tool.side_effect = MCPTimeoutError("Operation timed out during remote delete")
    manager._clients["srv-beta"] = client_mock
    manager._get_tracker("srv-beta").transition_to(ServerLifecycleState.READY)

    # Calling tool must propagate failure immediately, not retry in a loop
    result = await manager.invoke_tool("srv-beta", "delete_records", {"batch_id": "123"})
    assert result.success is False
    assert result.is_error is True
    assert "timed out" in (result.error or "").lower()
    # call_tool should be invoked exactly once (no blind retry on destructive/state-changing call)
    client_mock.call_tool.assert_awaited_once()
