# tests/gui/test_uia_inspector.py — Tests for Bounded Tree Walking and Priority Search
from unittest.mock import MagicMock, patch
import pytest

from core.execution.tier3_uia.uia_client import UIAClient
from core.execution.tier3_uia.uia_element import UIElement, BoundingBox
from core.execution.tier3_uia.uia_errors import UIAElementNotFoundError
from core.execution.tier3_uia.uia_inspector import UIAInspector


@pytest.fixture
def inspector():
    client = UIAClient()
    return UIAInspector(client=client)


def test_find_element_by_automation_id_fast_path(inspector):
    mock_win = MagicMock()
    mock_found = MagicMock()
    mock_found.CurrentName = "Save Button"
    mock_found.CurrentAutomationId = "btn_save"
    mock_found.CurrentControlType = 50000
    mock_found.CurrentClassName = "Button"
    rect = MagicMock()
    rect.left = 10; rect.top = 20; rect.right = 80; rect.bottom = 50
    mock_found.CurrentBoundingRectangle = rect
    mock_found.GetCurrentPattern.return_value = None

    mock_win.FindFirst.return_value = mock_found

    raw, model = inspector.find_element(mock_win, automation_id="btn_save")
    assert model.automation_id == "btn_save"
    assert model.name == "Save Button"


def test_find_element_by_name_and_control_type(inspector):
    mock_win = MagicMock()
    # Tree walk matching
    mock_walker = MagicMock()

    child1 = MagicMock()
    child1.CurrentName = "File Menu"
    child1.CurrentAutomationId = "menu_file"
    child1.CurrentControlType = 50009  # Menu
    child1.CurrentClassName = "MenuItem"
    child1.GetCurrentPattern.return_value = None

    child2 = MagicMock()
    child2.CurrentName = "Settings"
    child2.CurrentAutomationId = "btn_settings"
    child2.CurrentControlType = 50000  # Button
    child2.CurrentClassName = "Button"
    child2.GetCurrentPattern.return_value = None

    # TreeWalker returns child1 then child2
    mock_walker.GetFirstChildElement.side_effect = lambda node: child1 if node == mock_win else None
    mock_walker.GetNextSiblingElement.side_effect = lambda node: child2 if node == child1 else None

    mock_uia = MagicMock()
    mock_uia.ControlViewWalker = mock_walker
    mock_win.FindFirst.return_value = None

    with patch.object(inspector.client, "_get_uia", return_value=mock_uia):
        raw, model = inspector.find_element(mock_win, name="Settings", control_type="Button")
        assert model.name == "Settings"
        assert model.control_type == "Button"


def test_find_element_not_found_raises_structured_error(inspector):
    mock_win = MagicMock()
    mock_walker = MagicMock()
    mock_walker.GetFirstChildElement.return_value = None
    mock_uia = MagicMock()
    mock_uia.ControlViewWalker = mock_walker
    mock_win.FindFirst.return_value = None

    with patch.object(inspector.client, "_get_uia", return_value=mock_uia):
        with pytest.raises(UIAElementNotFoundError):
            inspector.find_element(mock_win, name="MissingElement")


def test_inspect_window_tree_respects_max_elements_bound(inspector):
    mock_win = MagicMock()
    mock_walker = MagicMock()

    # Create generator of endless children
    children = [MagicMock() for _ in range(50)]
    for i, c in enumerate(children):
        c.CurrentName = f"Element_{i}"
        c.CurrentAutomationId = f"id_{i}"
        c.CurrentControlType = 50020
        c.CurrentClassName = "Text"
        c.GetCurrentPattern.return_value = None

    mock_walker.GetFirstChildElement.side_effect = lambda node: children[0] if node == mock_win else None
    mock_walker.GetNextSiblingElement.side_effect = lambda node: children[children.index(node) + 1] if node in children and children.index(node) < len(children) - 1 else None

    mock_uia = MagicMock()
    mock_uia.ControlViewWalker = mock_walker

    with patch.object(inspector.client, "_get_uia", return_value=mock_uia):
        # Bound to max 10 elements
        tree = inspector.inspect_window_tree(mock_win, max_elements=10)
        # Root + 9 children = 10 elements
        assert len(tree) <= 10
