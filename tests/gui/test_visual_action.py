# tests/gui/test_visual_action.py — Tests for Controlled Visual Input Service
import time
from unittest.mock import MagicMock, patch
import pytest

from core.execution.tier3_uia.uia_element import BoundingBox
from core.execution.tier4_visual.coordinate_mapper import VirtualScreenMetrics, WindowGeometry
from core.execution.tier4_visual.screen_observer import VisualObservation
from core.execution.tier4_visual.visual_action import VisualActionExecutor, VisualActionResult
from core.execution.tier4_visual.visual_grounder import VisualTargetProposal


@pytest.fixture
def action_executor():
    return VisualActionExecutor()


@pytest.fixture
def mock_observation():
    return VisualObservation(
        observation_id="obs_act_1",
        timestamp=time.time(),
        capture_scope="window",
        capture_left=100,
        capture_top=100,
        capture_width=800,
        capture_height=600,
        image_width=800,
        image_height=600,
        image_bytes=b"dummy",
        target_hwnd=1234,
    )


@pytest.fixture
def mock_proposal():
    return VisualTargetProposal(
        target_description="Save",
        target_type="button",
        action="click",
        bounding_box=BoundingBox(left=100, top=50, right=180, bottom=90, width=80, height=40),
        confidence=0.9,
        reason="Save button",
        source="ocr",
        observation_id="obs_act_1",
    )


def test_execute_click_validated_coordinates(action_executor, mock_observation, mock_proposal):
    mock_geom = WindowGeometry(hwnd=1234, left=100, top=100, width=800, height=600)
    mock_vscreen = VirtualScreenMetrics(left=0, top=0, width=1920, height=1080)

    with patch.object(action_executor.mapper, "get_window_geometry", return_value=mock_geom), \
         patch.object(action_executor.mapper, "get_virtual_screen_metrics", return_value=mock_vscreen), \
         patch("pyautogui.click") as mock_click:

        res: VisualActionResult = action_executor.execute_click(mock_observation, mock_proposal)
        assert res.success is True
        assert res.action_type == "click"
        assert res.desktop_coordinates[0] > 100
        assert res.desktop_coordinates[1] > 100
        mock_click.assert_called_once()


def test_execute_hotkey_approved_combinations(action_executor):
    with patch("pyautogui.hotkey") as mock_hotkey:
        res: VisualActionResult = action_executor.execute_hotkey("ctrl", "s")
        assert res.success is True
        mock_hotkey.assert_called_once_with("ctrl", "s")


def test_execute_hotkey_disallowed_combination_rejected(action_executor):
    with patch("pyautogui.hotkey") as mock_hotkey:
        # e.g. Arbitrary win+r or dangerous system combos are not in approved list
        res: VisualActionResult = action_executor.execute_hotkey("win", "r")
        assert res.success is False
        assert "not in the approved hotkey allowlist" in (res.error or "")
        mock_hotkey.assert_not_called()
