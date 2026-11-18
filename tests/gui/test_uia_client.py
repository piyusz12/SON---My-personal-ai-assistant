# tests/gui/test_uia_client.py — Tests for UIA Client Wrapper and Model Extraction
from unittest.mock import MagicMock, patch
import pytest

from core.execution.tier3_uia.uia_client import UIAClient, CONTROL_TYPE_NAMES, PATTERN_NAMES
from core.execution.tier3_uia.uia_element import UIElement, BoundingBox
from core.execution.tier3_uia.uia_errors import UIAInitializationError, UIAWindowNotFoundError


@pytest.fixture
def uia_client():
    return UIAClient()


def test_raw_element_to_model(uia_client):
    mock_elem = MagicMock()
    mock_elem.CurrentName = "Save Document"
    mock_elem.CurrentAutomationId = "btn_save"
    mock_elem.CurrentClassName = "Button"
    mock_elem.CurrentControlType = 50000  # UIA_ButtonControlTypeId
    rect = MagicMock()
    rect.left = 100
    rect.top = 200
    rect.right = 200
    rect.bottom = 240
    mock_elem.CurrentBoundingRectangle = rect
    mock_elem.CurrentIsEnabled = 1
    mock_elem.CurrentIsOffscreen = 0
    mock_elem.CurrentHasKeyboardFocus = 0
    mock_elem.CurrentProcessId = 1234
    mock_elem.CurrentNativeWindowHandle = 5678
    mock_elem.GetRuntimeId.return_value = [42, 100, 1]

    # Mock patterns: supports Invoke (10000)
    mock_elem.GetCurrentPattern.side_effect = lambda pat_id: MagicMock() if pat_id == 10000 else None

    model: UIElement = uia_client.raw_element_to_model(mock_elem)

    assert model.name == "Save Document"
    assert model.automation_id == "btn_save"
    assert model.control_type == "Button"
    assert model.bounding_rectangle.left == 100
    assert model.bounding_rectangle.top == 200
    assert model.bounding_rectangle.width == 100
    assert model.bounding_rectangle.height == 40
    assert model.is_enabled is True
    assert model.is_offscreen is False
    assert model.process_id == 1234
    assert model.native_window_handle == 5678
    assert "Invoke" in model.supported_patterns


def test_ui_element_matches_query():
    elem = UIElement(
        name="Submit Form",
        automation_id="btn_submit",
        control_type="Button",
        class_name="WPFButton",
    )

    # Priority matching
    assert elem.matches_query(automation_id="btn_submit") is True
    assert elem.matches_query(automation_id="wrong_id") is False
    assert elem.matches_query(name="Submit Form") is True
    assert elem.matches_query(name="submit form") is True  # case-insensitive
    assert elem.matches_query(control_type="Button") is True
    assert elem.matches_query(class_name="WPFButton") is True


def test_list_windows_returns_non_empty_handles(uia_client):
    mock_child1 = MagicMock()
    mock_child1.CurrentName = "Notepad"
    mock_child1.CurrentNativeWindowHandle = 1001
    mock_child1.CurrentControlType = 50032
    mock_child1.CurrentBoundingRectangle.left = 0
    mock_child1.CurrentBoundingRectangle.right = 800
    mock_child1.CurrentBoundingRectangle.top = 0
    mock_child1.CurrentBoundingRectangle.bottom = 600

    mock_child2 = MagicMock()
    mock_child2.CurrentName = ""  # empty title
    mock_child2.CurrentNativeWindowHandle = 0

    mock_children = MagicMock()
    mock_children.Length = 2
    mock_children.GetElement.side_effect = lambda i: mock_child1 if i == 0 else mock_child2

    mock_root = MagicMock()
    mock_root.FindAll.return_value = mock_children

    mock_uia = MagicMock()
    mock_uia.GetRootElement.return_value = mock_root

    with patch.object(uia_client, "_get_uia", return_value=mock_uia):
        windows = uia_client.list_windows()
        assert len(windows) == 1
        assert windows[0].name == "Notepad"
        assert windows[0].native_window_handle == 1001


def test_find_window_not_found_raises_exception(uia_client):
    mock_children = MagicMock()
    mock_children.Length = 0
    mock_root = MagicMock()
    mock_root.FindAll.return_value = mock_children
    mock_uia = MagicMock()
    mock_uia.GetRootElement.return_value = mock_root

    with patch.object(uia_client, "_get_uia", return_value=mock_uia):
        with pytest.raises(UIAWindowNotFoundError):
            uia_client.find_window(title_pattern="NonExistentApplication12345")
