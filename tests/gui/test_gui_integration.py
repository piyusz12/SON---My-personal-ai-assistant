# tests/gui/test_gui_integration.py — End-to-End GUI Automation Integration Tests
from unittest.mock import AsyncMock, MagicMock, patch
import pytest

from core.execution.execution_result import ExecutionStatus, TierLevel
from core.execution.tier3_uia.adapters.calculator import CalculatorAdapter
from core.execution.tier3_uia.adapters.explorer import FileExplorerAdapter
from core.execution.tier3_uia.adapters.notepad import NotepadAdapter
from core.host_agent import host_agent
from core.security.context import create_trusted_context


def test_notepad_adapter_mock_workflow():
    notepad = NotepadAdapter()

    mock_win_elem = MagicMock()
    mock_win_model = MagicMock()
    mock_win_model.name = "Untitled - Notepad"

    mock_editor_elem = MagicMock()
    mock_editor_model = MagicMock()
    mock_editor_model.name = "Text Editor"

    # Mock window and editor discovery
    with patch.object(notepad.client, "find_window", return_value=(mock_win_elem, mock_win_model)), \
         patch.object(notepad.inspector, "find_element", return_value=(mock_editor_elem, mock_editor_model)), \
         patch.object(notepad.actions, "set_value") as mock_set_val, \
         patch.object(notepad.actions, "read_text") as mock_read_txt:

        mock_set_val.return_value = MagicMock(success=True, verification_status="VERIFIED_STATE_MATCH")
        mock_read_txt.return_value = MagicMock(success=True, resulting_state={"text": "SON V3 GUI automation test"})

        # 1. Write text
        res_write = notepad.set_content("SON V3 GUI automation test")
        assert res_write.success is True

        # 2. Read text back
        res_read = notepad.read_content()
        assert res_read.success is True
        assert res_read.resulting_state.get("text") == "SON V3 GUI automation test"


def test_calculator_adapter_mock_workflow():
    calc = CalculatorAdapter()

    mock_win_elem = MagicMock()
    mock_win_model = MagicMock()
    mock_btn_elem = MagicMock()
    mock_btn_model = MagicMock()
    mock_btn_model.name = "One"

    mock_res_elem = MagicMock()
    mock_res_model = MagicMock()
    mock_res_model.name = "Display is 42"

    with patch.object(calc.client, "find_window", return_value=(mock_win_elem, mock_win_model)), \
         patch.object(calc.inspector, "find_element") as mock_find_elem, \
         patch.object(calc.actions, "invoke_button") as mock_invoke:

        mock_find_elem.side_effect = lambda win, **kw: (mock_res_elem, mock_res_model) if kw.get("automation_id") == "CalculatorResults" else (mock_btn_elem, mock_btn_model)
        mock_invoke.return_value = MagicMock(success=True, verification_status="INVOKED_NO_EXCEPTION")

        # 1. Click button
        res_click = calc.click_button("1")
        assert res_click.success is True

        # 2. Read result
        result_text = calc.read_result()
        assert result_text == "42"


def test_explorer_adapter_mock_workflow():
    explorer = FileExplorerAdapter()

    mock_win_elem = MagicMock()
    mock_win_model = MagicMock()
    mock_win_model.name = "Documents - File Explorer"

    with patch.object(explorer.client, "find_window", return_value=(mock_win_elem, mock_win_model)):
        loc = explorer.read_current_location()
        assert loc == "Documents"


def test_host_agent_route_hybrid_execution():
    with patch.object(host_agent.execution_router, "route_hybrid") as mock_hybrid:
        mock_hybrid.return_value = MagicMock(
            is_success=True,
            tier_used=TierLevel.TIER3_UIA,
            output={"success": True},
        )

        res = host_agent.route_hybrid(
            target_description="Save",
            window_title="Notepad",
            action="click",
        )

        assert res.is_success is True
        assert res.tier_used == TierLevel.TIER3_UIA
        mock_hybrid.assert_called_once_with(
            target_description="Save",
            window_title="Notepad",
            action="click",
            text_to_type=None,
            context=None,
        )
