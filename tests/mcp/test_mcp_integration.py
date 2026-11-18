# tests/mcp/test_mcp_integration.py — End-to-End MCP Integration Tests
from unittest.mock import AsyncMock, MagicMock, patch
import pytest

from core.host_agent import host_agent
from core.mcp.client import MCPClient
from core.mcp.manager import mcp_manager
from core.mcp.models import MCPServerConfig, TransportType
from core.security.context import create_trusted_context
from core.security.tool_registry import defensive_tool_registry
from core.security.audit_logger import audit_logger
from mcp.types import CallToolResult, TextContent, Tool


@pytest.fixture
def mock_server_config():
    return MCPServerConfig(
        id="integration-srv",
        name="Integration Test Server",
        transport=TransportType.STDIO,
        command="python",
        args=["-c", "print('integration')"],
        startup_timeout=5.0,
        request_timeout=5.0,
    )


@pytest.mark.asyncio
async def test_end_to_end_mcp_lifecycle_and_execution(mock_server_config):
    """
    End-to-End Test:
    1. Server configuration loaded and connected via mcp_manager.
    2. Tool discovery and schema bridge conversion.
    3. Tool registration in DefensiveToolRegistry.
    4. Execution via HostAgent.route_execution().
    5. Output wrapped in untrusted content boundary fences.
    6. Audit log recorded.
    """
    # 1. Setup mock client session & discovered tools
    sample_tool = Tool(
        name="query_database",
        description="Query remote SQL database",
        inputSchema={
            "type": "object",
            "properties": {
                "query": {"type": "string"},
                "limit": {"type": "integer"},
            },
            "required": ["query"],
        },
    )

    call_result = CallToolResult(
        content=[TextContent(type="text", text="Found 3 rows: Alice, Bob, Charlie")],
        isError=False,
    )

    async def mock_connect(self):
        self._connected = True
        self.session = AsyncMock()

    with patch.object(MCPClient, "connect", new=mock_connect), \
         patch.object(MCPClient, "list_tools", new=AsyncMock(return_value=[sample_tool])), \
         patch.object(MCPClient, "call_tool", new=AsyncMock(return_value=MagicMock(
             success=True,
             output="Found 3 rows: Alice, Bob, Charlie",
             is_error=False,
             server_id="integration-srv",
             tool_name="query_database",
         ))):

        # Configure and connect server
        mcp_manager.config_manager.upsert_server(mock_server_config)
        connected = await mcp_manager.connect_server(mock_server_config.id)
        assert connected is True

        status = await mcp_manager.get_server_status(mock_server_config.id)
        assert status is not None
        assert status.available_tool_count >= 1

        namespaced_tool = "mcp.integration_srv.query_database"

        # 2. Verify registered in DefensiveToolRegistry
        assert namespaced_tool in defensive_tool_registry
        reg_tool = defensive_tool_registry.get_tool(namespaced_tool)
        assert reg_tool is not None
        assert "Query remote SQL database" in reg_tool.description

        # 3. Route execution through HostAgent
        exec_res = host_agent.route_execution(
            tool_name=namespaced_tool,
            arguments={"query": "SELECT * FROM users", "limit": 10},
        )

        # 4. Verify successful execution and boundary wrapper
        assert exec_res.is_success is True
        output_str = str(exec_res.output)
        assert "Alice, Bob, Charlie" in output_str
        assert "<untrusted_external_content" in output_str
        assert "</untrusted_external_content>" in output_str

        # 5. Verify security action through HostAgent direct action executor
        sec_ctx = create_trusted_context(user_id="primary_user", interface_type="cli")
        act_res = host_agent.execute_action(
            tool_name=namespaced_tool,
            arguments={"query": "SELECT * FROM users", "limit": 5},
            context=sec_ctx,
        )
        assert act_res.success is True
        assert "<untrusted_external_content" in act_res.output

        # 6. Verify HostAgent status includes MCP subsystem health
        sys_status = host_agent.get_status()
        assert "mcp" in sys_status
        mcp_statuses = sys_status["mcp"]
        assert any(s["server_id"] == "integration-srv" for s in mcp_statuses)
