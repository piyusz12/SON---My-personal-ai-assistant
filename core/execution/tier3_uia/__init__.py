# core/execution/tier3_uia/__init__.py — Tier 3 Windows UI Automation Subsystem
"""
Tier 3: Windows UI Automation Adapter for SON V3.
Enables structured, accessible control of Windows 10 and 11 applications through UIAutomationCore.
"""
import logging
import time
from typing import Any, Dict, Optional

from core.execution.execution_context import ExecutionContext
from core.execution.execution_result import (
    ExecutionResult,
    ExecutionStatus,
    TierLevel,
)
from core.execution.tier3_uia.adapters.calculator import CalculatorAdapter
from core.execution.tier3_uia.adapters.explorer import FileExplorerAdapter
from core.execution.tier3_uia.adapters.notepad import NotepadAdapter
from core.execution.tier3_uia.uia_actions import UIAActions
from core.execution.tier3_uia.uia_client import UIAClient
from core.execution.tier3_uia.uia_element import UIActionResult, UIElement
from core.execution.tier3_uia.uia_errors import UIAError
from core.execution.tier3_uia.uia_inspector import UIAInspector
from core.security.audit_logger import audit_logger

logger = logging.getLogger(__name__)


class UIATier:
    """Tier 3: Windows UI Automation Operations Adapter."""

    def __init__(self):
        self.client = UIAClient()
        self.inspector = UIAInspector(client=self.client)
        self.actions = UIAActions(client=self.client)
        self.notepad = NotepadAdapter(client=self.client, inspector=self.inspector, actions=self.actions)
        self.calculator = CalculatorAdapter(client=self.client, inspector=self.inspector, actions=self.actions)
        self.explorer = FileExplorerAdapter(client=self.client, inspector=self.inspector, actions=self.actions)

    def execute(
        self,
        tool_name: str,
        arguments: Dict[str, Any],
        context: Optional[ExecutionContext] = None,
    ) -> ExecutionResult:
        """Execute a UI Automation tool operation with structured result conversion."""
        start = time.perf_counter()
        ctx = context or ExecutionContext()
        output: Any = None
        error: Optional[str] = None
        status = ExecutionStatus.SUCCESS

        try:
            # ── Window & Tree Inspection ─────────────────────────────
            if tool_name == "uia_list_windows":
                windows = self.client.list_windows()
                output = [w.model_dump() for w in windows]

            elif tool_name == "uia_inspect_window":
                win_title = arguments.get("window_title", "")
                max_depth = int(arguments.get("max_depth", 5))
                max_elements = int(arguments.get("max_elements", 100))
                view_type = arguments.get("view_type", "control")

                win_elem, win_model = self.client.find_window(title_pattern=win_title)
                tree = self.inspector.inspect_window_tree(
                    win_elem,
                    max_depth=max_depth,
                    max_elements=max_elements,
                    view_type=view_type,
                )
                output = {
                    "window": win_model.model_dump(),
                    "elements_count": len(tree),
                    "elements": [e.model_dump() for e in tree],
                }

            elif tool_name == "uia_find_element":
                win_title = arguments.get("window_title", "")
                win_elem, _ = self.client.find_window(title_pattern=win_title)
                _, elem_model = self.inspector.find_element(
                    win_elem,
                    automation_id=arguments.get("automation_id"),
                    name=arguments.get("name"),
                    control_type=arguments.get("control_type"),
                    class_name=arguments.get("class_name"),
                )
                output = elem_model.model_dump()

            # ── Generic Element Actions ──────────────────────────────
            elif tool_name == "uia_invoke_element":
                win_title = arguments.get("window_title", "")
                win_elem, _ = self.client.find_window(title_pattern=win_title)
                raw_elem, elem_model = self.inspector.find_element(
                    win_elem,
                    automation_id=arguments.get("automation_id"),
                    name=arguments.get("name"),
                    control_type=arguments.get("control_type"),
                )
                res: UIActionResult = self.actions.invoke_button(
                    raw_elem,
                    target_name=elem_model.name or "element",
                    app_name=win_title,
                )
                output = res.model_dump()
                if not res.success:
                    status = ExecutionStatus.FAILURE
                    error = res.failure_reason

            elif tool_name == "uia_set_element_value":
                win_title = arguments.get("window_title", "")
                value = str(arguments.get("value", ""))
                win_elem, _ = self.client.find_window(title_pattern=win_title)
                raw_elem, elem_model = self.inspector.find_element(
                    win_elem,
                    automation_id=arguments.get("automation_id"),
                    name=arguments.get("name"),
                    control_type=arguments.get("control_type"),
                )
                res = self.actions.set_value(
                    raw_elem,
                    value=value,
                    target_name=elem_model.name or "element",
                    app_name=win_title,
                )
                output = res.model_dump()
                if not res.success:
                    status = ExecutionStatus.FAILURE
                    error = res.failure_reason

            elif tool_name == "uia_read_element_text":
                win_title = arguments.get("window_title", "")
                win_elem, _ = self.client.find_window(title_pattern=win_title)
                raw_elem, elem_model = self.inspector.find_element(
                    win_elem,
                    automation_id=arguments.get("automation_id"),
                    name=arguments.get("name"),
                    control_type=arguments.get("control_type"),
                )
                res = self.actions.read_text(
                    raw_elem,
                    target_name=elem_model.name or "element",
                    app_name=win_title,
                )
                output = res.model_dump()
                if not res.success:
                    status = ExecutionStatus.FAILURE
                    error = res.failure_reason

            elif tool_name == "uia_toggle_element":
                win_title = arguments.get("window_title", "")
                win_elem, _ = self.client.find_window(title_pattern=win_title)
                raw_elem, elem_model = self.inspector.find_element(
                    win_elem,
                    automation_id=arguments.get("automation_id"),
                    name=arguments.get("name"),
                    control_type=arguments.get("control_type", "CheckBox"),
                )
                res = self.actions.toggle_checkbox(
                    raw_elem,
                    target_name=elem_model.name or "element",
                    app_name=win_title,
                )
                output = res.model_dump()
                if not res.success:
                    status = ExecutionStatus.FAILURE
                    error = res.failure_reason

            elif tool_name == "uia_select_element":
                win_title = arguments.get("window_title", "")
                win_elem, _ = self.client.find_window(title_pattern=win_title)
                raw_elem, elem_model = self.inspector.find_element(
                    win_elem,
                    automation_id=arguments.get("automation_id"),
                    name=arguments.get("name"),
                    control_type=arguments.get("control_type"),
                )
                res = self.actions.select_item(
                    raw_elem,
                    target_name=elem_model.name or "element",
                    app_name=win_title,
                )
                output = res.model_dump()
                if not res.success:
                    status = ExecutionStatus.FAILURE
                    error = res.failure_reason

            elif tool_name in ("uia_expand_element", "uia_collapse_element"):
                win_title = arguments.get("window_title", "")
                expand = tool_name == "uia_expand_element"
                win_elem, _ = self.client.find_window(title_pattern=win_title)
                raw_elem, elem_model = self.inspector.find_element(
                    win_elem,
                    automation_id=arguments.get("automation_id"),
                    name=arguments.get("name"),
                    control_type=arguments.get("control_type"),
                )
                res = self.actions.expand_collapse(
                    raw_elem,
                    expand=expand,
                    target_name=elem_model.name or "element",
                    app_name=win_title,
                )
                output = res.model_dump()
                if not res.success:
                    status = ExecutionStatus.FAILURE
                    error = res.failure_reason

            elif tool_name == "uia_scroll_element":
                win_title = arguments.get("window_title", "")
                direction = arguments.get("direction", "down")
                win_elem, _ = self.client.find_window(title_pattern=win_title)
                raw_elem, elem_model = self.inspector.find_element(
                    win_elem,
                    automation_id=arguments.get("automation_id"),
                    name=arguments.get("name"),
                    control_type=arguments.get("control_type"),
                )
                res = self.actions.scroll(
                    raw_elem,
                    direction=direction,
                    target_name=elem_model.name or "element",
                    app_name=win_title,
                )
                output = res.model_dump()
                if not res.success:
                    status = ExecutionStatus.FAILURE
                    error = res.failure_reason

            # ── Application Adapters ─────────────────────────────────
            elif tool_name == "notepad_write_text":
                text = str(arguments.get("text", ""))
                res = self.notepad.set_content(text)
                output = res.model_dump()
                if not res.success:
                    status = ExecutionStatus.FAILURE
                    error = res.failure_reason

            elif tool_name == "notepad_read_text":
                res = self.notepad.read_content()
                output = res.model_dump()
                if not res.success:
                    status = ExecutionStatus.FAILURE
                    error = res.failure_reason

            elif tool_name == "calculator_click_button":
                btn = str(arguments.get("button", ""))
                res = self.calculator.click_button(btn)
                output = res.model_dump()
                if not res.success:
                    status = ExecutionStatus.FAILURE
                    error = res.failure_reason

            elif tool_name == "calculator_read_result":
                res_text = self.calculator.read_result()
                output = {"result": res_text}

            elif tool_name == "explorer_read_location":
                loc = self.explorer.read_current_location()
                output = {"current_location": loc}

            else:
                status = ExecutionStatus.FAILURE
                error = f"Unsupported Tier 3 UIA tool: '{tool_name}'"

        except UIAError as ue:
            status = ExecutionStatus.FAILURE
            error = str(ue)
        except Exception as e:
            logger.exception(f"[UIATier] Error executing '{tool_name}': {e}")
            status = ExecutionStatus.FAILURE
            error = str(e)

        duration = (time.perf_counter() - start) * 1000.0
        ev_type = "UIA_ACTION_COMPLETED" if status == ExecutionStatus.SUCCESS else "UIA_ACTION_FAILED"
        audit_logger.log_event(
            event_type=ev_type,
            tool_name=tool_name,
            arguments=arguments,
            status=status.value,
            details={"duration_ms": duration, "error": error},
        )

        return ExecutionResult(
            status=status,
            output=output,
            error=error,
            tier_used=TierLevel.TIER3_UIA,
            tool_name=tool_name,
            duration_ms=duration,
            verified=(status == ExecutionStatus.SUCCESS),
        )
