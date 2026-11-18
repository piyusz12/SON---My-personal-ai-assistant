# tests/mcp/test_mcp_client.py — Tests for MCP Client Wrapper
from unittest.mock import AsyncMock, MagicMock, patch
import pytest

from core.mcp.client import MCPClient
from core.mcp.errors import MCPConnectionError, MCPTimeoutError, MCPProtocolError
from core.mcp.models import MCPServerConfig, TransportType
from mcp.types import CallToolResult, TextContent, Tool


@pytest.fixture
def stdio_config():
    return MCPServerConfig(
        id="test-stdio",
        name="Test Stdio Server",
        transport=TransportType.STDIO,
        command="python",
        args=["-c", "print('server')"],
        startup_timeout=5.0,
        request_timeout=5.0,
    )


@pytest.fixture
def http_config():
    return MCPServerConfig(
        id="test-http",
        name="Test Remote HTTP Server",
        transport=TransportType.STREAMABLE_HTTP,
        url="https://mcp.example.com/stream",
        startup_timeout=5.0,
        request_timeout=5.0,
    )


@pytest.mark.asyncio
async def test_client_connect_stdio_success(stdio_config):
    client = MCPClient(stdio_config)

    mock_session = AsyncMock()
    mock_session.initialize.return_value = MagicMock()
    mock_info = MagicMock()
    mock_info.name = "test_server"
    mock_info.version = "1.0"
    mock_session.server_info = mock_info
    mock_session.server_capabilities = MagicMock()

    with patch("core.mcp.client.stdio_client") as mock_stdio, \
         patch("core.mcp.client.ClientSession") as mock_session_cls:

        mock_stdio.return_value.__aenter__.return_value = (MagicMock(), MagicMock())
        mock_session_cls.return_value.__aenter__.return_value = mock_session

        await client.connect()

        assert client.is_connected is True
        assert client.server_info.get("name") == "test_server"
        mock_session.initialize.assert_awaited_once()

        await client.disconnect()
        assert client.is_connected is False


@pytest.mark.asyncio
async def test_client_connect_http_success(http_config):
    client = MCPClient(http_config)

    mock_session = AsyncMock()
    mock_session.initialize.return_value = MagicMock()
    mock_info = MagicMock()
    mock_info.name = "remote_server"
    mock_info.version = "2.0"
    mock_session.server_info = mock_info

    with patch("core.mcp.client.streamable_http_client") as mock_http, \
         patch("core.mcp.client.ClientSession") as mock_session_cls:

        mock_http.return_value.__aenter__.return_value = (MagicMock(), MagicMock())
        mock_session_cls.return_value.__aenter__.return_value = mock_session

        await client.connect()
        assert client.is_connected is True
        assert client.server_info.get("name") == "remote_server"

        await client.disconnect()
        assert client.is_connected is False


@pytest.mark.asyncio
async def test_client_list_tools(stdio_config):
    client = MCPClient(stdio_config)
    client._connected = True
    client.session = AsyncMock()

    sample_tool = Tool(
        name="test_tool",
        description="A test tool",
        inputSchema={"type": "object", "properties": {"q": {"type": "string"}}},
    )
    client.session.list_tools.return_value = MagicMock(tools=[sample_tool])

    tools = await client.list_tools()
    assert len(tools) == 1
    assert tools[0].name == "test_tool"


@pytest.mark.asyncio
async def test_client_call_tool_success(stdio_config):
    client = MCPClient(stdio_config)
    client._connected = True
    client.session = AsyncMock()

    res_mock = MagicMock()
    res_mock.content = [TextContent(type="text", text="Tool output result")]
    res_mock.is_error = False
    client.session.call_tool.return_value = res_mock

    result = await client.call_tool("search", {"q": "python"})
    assert result.success is True
    assert result.output == "Tool output result"
    assert result.is_error is False


@pytest.mark.asyncio
async def test_client_call_tool_error_handling(stdio_config):
    client = MCPClient(stdio_config)
    client._connected = True
    client.session = AsyncMock()

    res_mock = MagicMock()
    res_mock.content = [TextContent(type="text", text="Error: Resource not found")]
    res_mock.is_error = True
    client.session.call_tool.return_value = res_mock

    result = await client.call_tool("search", {"q": "missing"})
    assert result.success is False
    assert result.is_error is True
    assert "Resource not found" in result.error
