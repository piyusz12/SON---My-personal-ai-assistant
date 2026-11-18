# tests/mcp/test_mcp_lifecycle.py — Tests for MCP Lifecycle & Reconnection
import pytest
from core.mcp.lifecycle import ServerLifecycleTracker
from core.mcp.models import MCPServerConfig, ServerLifecycleState, TransportType


@pytest.fixture
def tracker():
    cfg = MCPServerConfig(
        id="test-srv",
        name="Test Server",
        transport=TransportType.STDIO,
        command="python",
        max_reconnect_attempts=3,
        reconnect_backoff_base=2.0,
    )
    return ServerLifecycleTracker(cfg)


def test_initial_lifecycle_state(tracker):
    assert tracker.state == ServerLifecycleState.DISCONNECTED
    assert tracker.can_reconnect() is True


def test_lifecycle_transitions(tracker):
    tracker.set_state(ServerLifecycleState.CONNECTING)
    assert tracker.state == ServerLifecycleState.CONNECTING

    tracker.set_state(ServerLifecycleState.READY)
    assert tracker.state == ServerLifecycleState.READY
    assert tracker.last_connected_at is not None
    assert tracker.reconnect_attempts == 0


def test_exponential_backoff_delay(tracker):
    tracker.reconnect_attempts = 1
    d1 = tracker.compute_backoff_delay()
    tracker.reconnect_attempts = 2
    d2 = tracker.compute_backoff_delay()
    tracker.reconnect_attempts = 3
    d3 = tracker.compute_backoff_delay()

    assert d1 < d2 < d3
    assert d3 <= 60.5


def test_reconnection_exhaustion(tracker):
    tracker.reconnect_attempts = 3
    assert tracker.can_reconnect() is False


def test_status_snapshot(tracker):
    tracker.set_state(ServerLifecycleState.READY)
    tracker.tools_count = 5
    tracker.registered_tool_names = ["mcp.test.tool1", "mcp.test.tool2"]

    snap = tracker.get_status_snapshot()
    assert snap.server_id == "test-srv"
    assert snap.state == ServerLifecycleState.READY
    assert snap.available_tool_count == 5
    assert len(snap.tools) == 2
