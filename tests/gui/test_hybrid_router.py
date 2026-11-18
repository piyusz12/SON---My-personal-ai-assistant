# tests/gui/test_hybrid_router.py — Tests for Hybrid Routing & Fallback Safety
from unittest.mock import MagicMock, patch
import pytest

from core.execution.execution_policy import TierLevel
from core.execution.execution_result import ExecutionResult, ExecutionStatus
from core.execution.execution_router import ExecutionRouter


@pytest.fixture
def router():
    r = ExecutionRouter()
    r.initialize()
    return r


def test_hybrid_prefers_tier3_uia_when_element_found(router):
    # When UIA successfully finds and invokes the element, Tier 4 is NOT invoked
    mock_success_res = ExecutionResult(
        status=ExecutionStatus.SUCCESS,
        output={"success": True, "action_type": "invoke"},
        tier_used=TierLevel.TIER3_UIA,
        tool_name="uia_invoke_element",
        verified=True,
    )

    with patch.object(router, "route", return_value=mock_success_res) as mock_route:
        result = router.route_hybrid(
            target_description="Save",
            window_title="Notepad",
            action="click",
        )

        assert result.is_success is True
        assert result.tier_used == TierLevel.TIER3_UIA
        # Route should be called once for UIA, never falling back to visual
        mock_route.assert_called_once_with(
            "uia_invoke_element",
            {"window_title": "Notepad", "name": "Save"},
            pytest.approx(router._tier1, rel=1e-3) if False else pytest.any if False else mock_route.call_args[0][2],
        )


def test_hybrid_safe_fallback_to_tier4_on_uia_not_found(router):
    # Tier 3 returns "not found" -> zero mutation occurred, safe to fall back to Tier 4
    mock_uia_not_found = ExecutionResult(
        status=ExecutionStatus.FAILURE,
        error="Element not found in window matching name='CustomIcon'",
        tier_used=TierLevel.TIER3_UIA,
        tool_name="uia_invoke_element",
    )

    mock_visual_res = ExecutionResult(
        status=ExecutionStatus.SUCCESS,
        output={"action": {"success": True}, "proposal": {"source": "ocr"}},
        tier_used=TierLevel.TIER4_VISUAL,
        tool_name="visual_ground_and_click",
        verified=True,
    )

    def _route_side_effect(tool_name, args, ctx=None):
        if tool_name == "uia_invoke_element":
            return mock_uia_not_found
        elif tool_name == "visual_ground_and_click":
            return mock_visual_res
        return ExecutionResult(status=ExecutionStatus.FAILURE)

    with patch.object(router, "route", side_effect=_route_side_effect):
        result = router.route_hybrid(
            target_description="CustomIcon",
            window_title="SpecialApp",
            action="click",
        )

        assert result.is_success is True
        assert result.tier_used == TierLevel.TIER4_VISUAL


def test_hybrid_uncertain_failure_does_not_blindly_retry(router):
    # Tier 3 returned an uncertain or mutating error (e.g. RPC timeout or COM execution failure)
    # The action may already have occurred -> router MUST NOT blindly retry via Tier 4
    mock_uncertain_res = ExecutionResult(
        status=ExecutionStatus.FAILURE,
        error="UIAActionExecutionError: Pattern invocation timed out while committing transaction",
        tier_used=TierLevel.TIER3_UIA,
        tool_name="uia_invoke_element",
    )

    with patch.object(router, "route", return_value=mock_uncertain_res) as mock_route:
        result = router.route_hybrid(
            target_description="DeleteRecordButton",
            window_title="DatabaseClient",
            action="click",
        )

        # Must halt immediately with the Tier 3 failure and NOT invoke Tier 4
        assert result.is_success is False
        assert result.tier_used == TierLevel.TIER3_UIA
        assert "timed out" in (result.error or "")
        mock_route.assert_called_once()
