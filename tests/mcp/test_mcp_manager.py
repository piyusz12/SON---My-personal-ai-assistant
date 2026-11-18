# tests/mcp/test_mcp_manager.py — Tests for MCP Subsystem Manager
from unittest.mock import AsyncMock, MagicMock, patch
import pytest

from core.mcp.config import MCPConfigManager
from core.mcp.manager import MCPManager
from core.mcp.models import MCPServerConfig, ServerLifecycleState, TransportType


@pytest.fixture
def mock_config_mgr(tmp_path):
    cfg_file = tmp_path / "test_mcp_servers.json"
    mgr = MCPConfigManager(config_file=cfg_file)
    mgr.add_server(MCPServerConfig(
        id="srv1",
        name="Server One",
        transport=TransportType.STDIO,
        command="python",
        args=["-V"],
        enabled=True,
    ))
    mgr.add_server(MCPServerConfig(
        id="srv2",
        name="Server Two",
        transport=TransportType.STREAMABLE_HTTP,
        url="https://mcp2.example.com",
        enabled=False,
    ))
    return mgr


@pytest.mark.asyncio
async def test_manager_get_statuses(mock_config_mgr):
    manager = MCPManager(config_mgr=mock_config_mgr)
    statuses = manager.get_all_statuses()
    assert len(statuses) == 2
    s1 = next(s for s in statuses if s.server_id == "srv1")
    s2 = next(s for s in statuses if s.server_id == "srv2")
    assert s1.state == ServerLifecycleState.DISCONNECTED
    assert s2.state == ServerLifecycleState.DISABLED


@pytest.mark.asyncio
async def test_manager_connect_and_disconnect(mock_config_mgr):
    manager = MCPManager(config_mgr=mock_config_mgr)

    mock_client = AsyncMock()
    mock_client.connect.return_value = None
    mock_client.list_tools.return_value = []
    mock_client.is_connected = True

    with patch("core.mcp.manager.MCPClient", return_value=mock_client):
        success = await manager.connect_server("srv1")
        assert success is True

        status = await manager.get_server_status("srv1")
        assert status.state == ServerLifecycleState.READY

        # Disconnect
        disc_ok = await manager.disconnect_server("srv1")
        assert disc_ok is True
        status2 = await manager.get_server_status("srv1")
        assert status2.state == ServerLifecycleState.DISCONNECTED


@pytest.mark.asyncio
async def test_manager_failure_isolation(mock_config_mgr):
    # srv1 succeeds, srv2 fails -> srv1 must still be ready
    mock_config_mgr.set_server_enabled("srv2", True)
    manager = MCPManager(config_mgr=mock_config_mgr)

    def client_factory(cfg, env=None):
        m = AsyncMock()
        if cfg.id == "srv1":
            m.connect.return_value = None
            m.list_tools.return_value = []
            m.is_connected = True
        else:
            m.connect.side_effect = RuntimeError("Simulated connection failure on srv2")
            m.is_connected = False
        return m

    with patch("core.mcp.manager.MCPClient", side_effect=client_factory):
        s1_ok = await manager.connect_server("srv1")
        s2_ok = await manager.connect_server("srv2")

        assert s1_ok is True
        assert s2_ok is False

        st1 = await manager.get_server_status("srv1")
        st2 = await manager.get_server_status("srv2")

        assert st1.state == ServerLifecycleState.READY
        assert st2.state == ServerLifecycleState.ERROR
        assert "Simulated connection failure" in st2.last_error
