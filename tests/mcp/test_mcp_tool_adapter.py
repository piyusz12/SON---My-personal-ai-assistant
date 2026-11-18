# tests/mcp/test_mcp_tool_adapter.py — Tests for MCP Tool Adapter & Registry Integration
from unittest.mock import AsyncMock, MagicMock
import pytest

from core.mcp.models import MCPServerConfig, MCPToolCallResult, TransportType
from core.mcp.tool_adapter import MCPToolAdapter, classify_mcp_tool_risk
from core.security.policy import RiskTier
from core.security.tool_registry import defensive_tool_registry
from mcp.types import Tool


@pytest.fixture
def mock_manager():
    mgr = MagicMock()
    mgr.invoke_tool = AsyncMock()
    return mgr


@pytest.fixture
def server_cfg():
    return MCPServerConfig(
        id="adapter-srv",
        name="Adapter Test Server",
        transport=TransportType.STDIO,
        command="python",
        risk_overrides={"special_push": "HIGH"},
    )


def test_classify_mcp_tool_risk_heuristics(server_cfg):
    # Read/query tools default to LOW
    assert classify_mcp_tool_risk("search_documents", "Search files", server_cfg) == RiskTier.LOW
    assert classify_mcp_tool_risk("get_info", "Read status", server_cfg) == RiskTier.LOW

    # Reversible actions classify to MEDIUM
    assert classify_mcp_tool_risk("create_item", "Create new record", server_cfg) == RiskTier.MEDIUM
    assert classify_mcp_tool_risk("update_user", "Update name", server_cfg) == RiskTier.MEDIUM

    # Sensitive/destructive actions classify to HIGH
    assert classify_mcp_tool_risk("delete_database", "Permanently delete database", server_cfg) == RiskTier.HIGH
    assert classify_mcp_tool_risk("kill_process", "Terminate task", server_cfg) == RiskTier.HIGH

    # Override from config
    assert classify_mcp_tool_risk("special_push", "Normal action", server_cfg) == RiskTier.HIGH


def test_adapt_and_register_tool(mock_manager, server_cfg):
    adapter = MCPToolAdapter(manager=mock_manager)

    raw_tool = Tool(
        name="lookup_customer",
        description="Lookup customer details by id",
        inputSchema={
            "type": "object",
            "properties": {"customer_id": {"type": "integer"}},
            "required": ["customer_id"],
        },
    )

    tool_def = adapter.adapt_and_register(server_cfg, raw_tool)
    assert tool_def is not None
    assert tool_def.namespaced_name == "mcp.adapter_srv.lookup_customer"
    assert tool_def.risk_tier == "LOW"

    # Verify registered in DefensiveToolRegistry
    reg_tool = defensive_tool_registry.get_tool("mcp.adapter_srv.lookup_customer")
    assert reg_tool is not None
    assert reg_tool.is_external_output is True


def test_tool_execution_handler_wraps_untrusted_output(mock_manager, server_cfg):
    adapter = MCPToolAdapter(manager=mock_manager)

    raw_tool = Tool(
        name="fetch_data",
        description="Fetch external payload",
        inputSchema={"type": "object", "properties": {"target": {"type": "string"}}},
    )
    tool_def = adapter.adapt_and_register(server_cfg, raw_tool)

    # Mock manager response
    mock_manager.invoke_tool.return_value = MCPToolCallResult(
        success=True,
        server_id=server_cfg.id,
        tool_name="fetch_data",
        output="External payload data",
        is_error=False,
    )

    reg_tool = defensive_tool_registry.get_tool(tool_def.namespaced_name)
    handler_result = reg_tool.handler(target="profile")

    # Output must be wrapped with untrusted boundary delimiter
    assert "External payload data" in handler_result
    assert "<untrusted_external_content" in handler_result
    assert "</untrusted_external_content>" in handler_result
