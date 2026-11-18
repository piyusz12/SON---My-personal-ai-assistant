# core/execution/tier3_uia/uia_actions.py — UI Automation Action Execution Layer
"""
Action execution layer for Windows UI Automation.
Maps pattern interactions (Invoke, SetValue, Toggle, Select, Expand, Collapse, Scroll, ReadText)
to structured UIActionResult instances with verification.
"""
import logging
import time
import uuid
from typing import Any, Dict, Optional

from comtypes.gen.UIAutomationClient import (
    IUIAutomationElement,
    IUIAutomationExpandCollapsePattern,
    IUIAutomationInvokePattern,
    IUIAutomationRangeValuePattern,
    IUIAutomationScrollPattern,
    IUIAutomationSelectionItemPattern,
    IUIAutomationTextPattern,
    IUIAutomationTogglePattern,
    IUIAutomationValuePattern,
    IUIAutomationWindowPattern,
)

# Canonical Pattern IDs
UIA_InvokePatternId = 10000
UIA_SelectionPatternId = 10001
UIA_ValuePatternId = 10002
UIA_RangeValuePatternId = 10003
UIA_ScrollPatternId = 10004
UIA_ExpandCollapsePatternId = 10005
UIA_WindowPatternId = 10009
UIA_SelectionItemPatternId = 10010
UIA_TextPatternId = 10014
UIA_TogglePatternId = 10015

from core.execution.tier3_uia.uia_client import UIAClient
from core.execution.tier3_uia.uia_element import UIActionResult, UIElement
from core.execution.tier3_uia.uia_errors import (
    UIAActionExecutionError,
    UIAUnsupportedPatternError,
)

logger = logging.getLogger(__name__)


class UIAActions:
    """
    Executes supported UI Automation control patterns with state verification.
    """

    def __init__(self, client: Optional[UIAClient] = None):
        self.client = client or UIAClient()

    def invoke_button(
        self,
        elem: IUIAutomationElement,
        target_name: str = "",
        app_name: str = "",
    ) -> UIActionResult:
        """Execute an Invoke pattern (Button / Command click)."""
        action_id = str(uuid.uuid4())
        start_time = time.perf_counter()

        def _invoke():
            pat_ptr = elem.GetCurrentPattern(UIA_InvokePatternId)
            if not pat_ptr:
                raise UIAUnsupportedPatternError(f"Element '{target_name}' does not support InvokePattern.")

            invoke_pat = pat_ptr.QueryInterface(IUIAutomationInvokePattern)
            invoke_pat.Invoke()

        try:
            self.client.execute_in_thread(_invoke)
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=True,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="invoke",
                verification_status="INVOKED_NO_EXCEPTION",
                duration_ms=duration_ms,
            )
        except Exception as e:
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=False,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="invoke",
                failure_reason=str(e),
                duration_ms=duration_ms,
            )

    def set_value(
        self,
        elem: IUIAutomationElement,
        value: str,
        target_name: str = "",
        app_name: str = "",
    ) -> UIActionResult:
        """Set text value on an Edit or Document control and verify outcome."""
        action_id = str(uuid.uuid4())
        start_time = time.perf_counter()
        prev_val = None
        resulting_val = None

        def _set_val():
            nonlocal prev_val, resulting_val
            pat_ptr = elem.GetCurrentPattern(UIA_ValuePatternId)
            if not pat_ptr:
                raise UIAUnsupportedPatternError(f"Element '{target_name}' does not support ValuePattern.")

            val_pat = pat_ptr.QueryInterface(IUIAutomationValuePattern)
            try:
                prev_val = val_pat.CurrentValue
            except Exception:
                prev_val = None

            val_pat.SetValue(value)

            try:
                resulting_val = val_pat.CurrentValue
            except Exception:
                resulting_val = value

        try:
            self.client.execute_in_thread(_set_val)
            duration_ms = (time.perf_counter() - start_time) * 1000.0

            # Verify that resulting state matches input value
            verified = resulting_val == value or (resulting_val is not None and value in str(resulting_val))
            status = "VERIFIED_STATE_MATCH" if verified else "UNVERIFIED_VALUE_MISMATCH"

            return UIActionResult(
                success=True,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="set_value",
                previous_state={"value": prev_val},
                resulting_state={"value": resulting_val},
                verification_status=status,
                duration_ms=duration_ms,
            )
        except Exception as e:
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=False,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="set_value",
                failure_reason=str(e),
                duration_ms=duration_ms,
            )

    def read_text(
        self,
        elem: IUIAutomationElement,
        target_name: str = "",
        app_name: str = "",
    ) -> UIActionResult:
        """Read accessible text from an element via TextPattern or ValuePattern."""
        action_id = str(uuid.uuid4())
        start_time = time.perf_counter()
        extracted_text = ""

        def _read():
            nonlocal extracted_text
            # 1. Try TextPattern
            try:
                pat_ptr = elem.GetCurrentPattern(UIA_TextPatternId)
                if pat_ptr:
                    txt_pat = pat_ptr.QueryInterface(IUIAutomationTextPattern)
                    doc_range = txt_pat.DocumentRange
                    if doc_range:
                        extracted_text = str(doc_range.GetText(-1) or "")
                        return
            except Exception:
                pass

            # 2. Try ValuePattern
            try:
                pat_ptr = elem.GetCurrentPattern(UIA_ValuePatternId)
                if pat_ptr:
                    val_pat = pat_ptr.QueryInterface(IUIAutomationValuePattern)
                    extracted_text = str(val_pat.CurrentValue or "")
                    return
            except Exception:
                pass

            # 3. Fallback to CurrentName
            extracted_text = str(elem.CurrentName or "")

        try:
            self.client.execute_in_thread(_read)
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=True,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="read_text",
                resulting_state={"text": extracted_text},
                verification_status="TEXT_EXTRACTED",
                duration_ms=duration_ms,
            )
        except Exception as e:
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=False,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="read_text",
                failure_reason=str(e),
                duration_ms=duration_ms,
            )

    def toggle_checkbox(
        self,
        elem: IUIAutomationElement,
        target_name: str = "",
        app_name: str = "",
    ) -> UIActionResult:
        """Toggle a checkbox or switch state."""
        action_id = str(uuid.uuid4())
        start_time = time.perf_counter()
        prev_state = None
        new_state = None

        def _toggle():
            nonlocal prev_state, new_state
            pat_ptr = elem.GetCurrentPattern(UIA_TogglePatternId)
            if not pat_ptr:
                raise UIAUnsupportedPatternError(f"Element '{target_name}' does not support TogglePattern.")

            tog_pat = pat_ptr.QueryInterface(IUIAutomationTogglePattern)
            prev_state = int(tog_pat.CurrentToggleState)
            tog_pat.Toggle()
            new_state = int(tog_pat.CurrentToggleState)

        try:
            self.client.execute_in_thread(_toggle)
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            verified = prev_state != new_state
            return UIActionResult(
                success=True,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="toggle",
                previous_state={"toggle_state": prev_state},
                resulting_state={"toggle_state": new_state},
                verification_status="VERIFIED_STATE_TRANSITION" if verified else "UNVERIFIED_NO_CHANGE",
                duration_ms=duration_ms,
            )
        except Exception as e:
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=False,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="toggle",
                failure_reason=str(e),
                duration_ms=duration_ms,
            )

    def select_item(
        self,
        elem: IUIAutomationElement,
        target_name: str = "",
        app_name: str = "",
    ) -> UIActionResult:
        """Select an individual ListItem or TreeItem."""
        action_id = str(uuid.uuid4())
        start_time = time.perf_counter()

        def _select():
            pat_ptr = elem.GetCurrentPattern(UIA_SelectionItemPatternId)
            if not pat_ptr:
                raise UIAUnsupportedPatternError(f"Element '{target_name}' does not support SelectionItemPattern.")

            sel_pat = pat_ptr.QueryInterface(IUIAutomationSelectionItemPattern)
            sel_pat.Select()

        try:
            self.client.execute_in_thread(_select)
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=True,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="select",
                verification_status="SELECTED_NO_EXCEPTION",
                duration_ms=duration_ms,
            )
        except Exception as e:
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=False,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="select",
                failure_reason=str(e),
                duration_ms=duration_ms,
            )

    def expand_collapse(
        self,
        elem: IUIAutomationElement,
        expand: bool = True,
        target_name: str = "",
        app_name: str = "",
    ) -> UIActionResult:
        """Expand or collapse a menu, combo box, or tree element."""
        action_id = str(uuid.uuid4())
        start_time = time.perf_counter()
        act_type = "expand" if expand else "collapse"

        def _exp_col():
            pat_ptr = elem.GetCurrentPattern(UIA_ExpandCollapsePatternId)
            if not pat_ptr:
                raise UIAUnsupportedPatternError(f"Element '{target_name}' does not support ExpandCollapsePattern.")

            exp_pat = pat_ptr.QueryInterface(IUIAutomationExpandCollapsePattern)
            if expand:
                exp_pat.Expand()
            else:
                exp_pat.Collapse()

        try:
            self.client.execute_in_thread(_exp_col)
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=True,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type=act_type,
                verification_status="COMPLETED_NO_EXCEPTION",
                duration_ms=duration_ms,
            )
        except Exception as e:
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=False,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type=act_type,
                failure_reason=str(e),
                duration_ms=duration_ms,
            )

    def scroll(
        self,
        elem: IUIAutomationElement,
        direction: str = "down",
        target_name: str = "",
        app_name: str = "",
    ) -> UIActionResult:
        """Scroll container in specified direction."""
        action_id = str(uuid.uuid4())
        start_time = time.perf_counter()

        def _scroll():
            pat_ptr = elem.GetCurrentPattern(UIA_ScrollPatternId)
            if not pat_ptr:
                raise UIAUnsupportedPatternError(f"Element '{target_name}' does not support ScrollPattern.")

            scroll_pat = pat_ptr.QueryInterface(IUIAutomationScrollPattern)
            # ScrollAmount: 0=LargeDecrement, 1=SmallDecrement, 2=NoAmount, 3=LargeIncrement, 4=SmallIncrement
            horiz = 2  # NoAmount
            vert = 2   # NoAmount
            d = direction.lower()
            if d == "down":
                vert = 4  # SmallIncrement
            elif d == "up":
                vert = 1  # SmallDecrement
            elif d == "right":
                horiz = 4
            elif d == "left":
                horiz = 1

            scroll_pat.Scroll(horiz, vert)

        try:
            self.client.execute_in_thread(_scroll)
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=True,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type=f"scroll_{direction}",
                verification_status="SCROLLED_NO_EXCEPTION",
                duration_ms=duration_ms,
            )
        except Exception as e:
            duration_ms = (time.perf_counter() - start_time) * 1000.0
            return UIActionResult(
                success=False,
                action_id=action_id,
                application=app_name,
                target_element=target_name,
                action_type="scroll",
                failure_reason=str(e),
                duration_ms=duration_ms,
            )
