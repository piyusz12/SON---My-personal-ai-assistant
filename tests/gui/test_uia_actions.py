# tests/gui/test_uia_actions.py — Tests for UIA Pattern Execution & Verification
from unittest.mock import MagicMock, patch
import pytest

from core.execution.tier3_uia.uia_actions import UIAActions
from core.execution.tier3_uia.uia_client import UIAClient
from core.execution.tier3_uia.uia_element import UIActionResult
from core.execution.tier3_uia.uia_errors import UIAUnsupportedPatternError


@pytest.fixture
def uia_actions():
    client = UIAClient()
    return UIAActions(client=client)


def test_invoke_button_success(uia_actions):
    mock_elem = MagicMock()
    mock_pat_ptr = MagicMock()
    mock_invoke_pat = MagicMock()
    mock_pat_ptr.QueryInterface.return_value = mock_invoke_pat
    mock_elem.GetCurrentPattern.return_value = mock_pat_ptr

    res: UIActionResult = uia_actions.invoke_button(mock_elem, target_name="Submit", app_name="App")
    assert res.success is True
    assert res.action_type == "invoke"
    assert res.verification_status == "INVOKED_NO_EXCEPTION"
    mock_invoke_pat.Invoke.assert_called_once()


def test_invoke_button_unsupported_pattern(uia_actions):
    mock_elem = MagicMock()
    mock_elem.GetCurrentPattern.return_value = None  # does not support Invoke

    res: UIActionResult = uia_actions.invoke_button(mock_elem, target_name="LabelOnly")
    assert res.success is False
    assert "does not support InvokePattern" in (res.failure_reason or "")


def test_set_value_verified_match(uia_actions):
    mock_elem = MagicMock()
    mock_val_pat = MagicMock()
    mock_val_pat.CurrentValue = "New Value Text"

    mock_pat_ptr = MagicMock()
    mock_pat_ptr.QueryInterface.return_value = mock_val_pat
    mock_elem.GetCurrentPattern.return_value = mock_pat_ptr

    res: UIActionResult = uia_actions.set_value(mock_elem, value="New Value Text", target_name="Editor")
    assert res.success is True
    assert res.action_type == "set_value"
    assert res.verification_status == "VERIFIED_STATE_MATCH"
    assert res.resulting_state.get("value") == "New Value Text"
    mock_val_pat.SetValue.assert_called_once_with("New Value Text")


def test_toggle_checkbox_verified_transition(uia_actions):
    mock_elem = MagicMock()
    mock_tog_pat = MagicMock()
    # First query prev=0 (unchecked), second query curr=1 (checked)
    mock_tog_pat.CurrentToggleState = 0
    def _toggle_side_effect():
        mock_tog_pat.CurrentToggleState = 1
    mock_tog_pat.Toggle.side_effect = _toggle_side_effect

    mock_pat_ptr = MagicMock()
    mock_pat_ptr.QueryInterface.return_value = mock_tog_pat
    mock_elem.GetCurrentPattern.return_value = mock_pat_ptr

    res: UIActionResult = uia_actions.toggle_checkbox(mock_elem, target_name="AgreeTerms")
    assert res.success is True
    assert res.verification_status == "VERIFIED_STATE_TRANSITION"
    assert res.previous_state.get("toggle_state") == 0
    assert res.resulting_state.get("toggle_state") == 1


def test_read_text_via_text_pattern(uia_actions):
    mock_elem = MagicMock()
    mock_txt_pat = MagicMock()
    mock_doc_range = MagicMock()
    mock_doc_range.GetText.return_value = "Extracted paragraph content."
    mock_txt_pat.DocumentRange = mock_doc_range

    mock_pat_ptr = MagicMock()
    mock_pat_ptr.QueryInterface.return_value = mock_txt_pat
    mock_elem.GetCurrentPattern.return_value = mock_pat_ptr

    res: UIActionResult = uia_actions.read_text(mock_elem, target_name="DocArea")
    assert res.success is True
    assert res.verification_status == "TEXT_EXTRACTED"
    assert res.resulting_state.get("text") == "Extracted paragraph content."
