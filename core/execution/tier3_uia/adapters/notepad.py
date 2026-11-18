# core/execution/tier3_uia/adapters/notepad.py — Notepad Automation Adapter
"""
High-reliability UI Automation adapter for Windows 10 & 11 Notepad.
Supports text entry, document inspection, and content verification.
"""
import logging
from typing import Optional, Tuple

from comtypes.gen.UIAutomationClient import IUIAutomationElement

from core.execution.tier3_uia.uia_actions import UIAActions
from core.execution.tier3_uia.uia_client import UIAClient
from core.execution.tier3_uia.uia_element import UIActionResult, UIElement
from core.execution.tier3_uia.uia_errors import UIAElementNotFoundError
from core.execution.tier3_uia.uia_inspector import UIAInspector

logger = logging.getLogger(__name__)


class NotepadAdapter:
    """Automates Notepad operations via structured UI Automation."""

    def __init__(
        self,
        client: Optional[UIAClient] = None,
        inspector: Optional[UIAInspector] = None,
        actions: Optional[UIAActions] = None,
    ):
        self.client = client or UIAClient()
        self.inspector = inspector or UIAInspector(client=self.client)
        self.actions = actions or UIAActions(client=self.client)

    def find_window(self) -> Tuple[IUIAutomationElement, UIElement]:
        """Locate open Notepad window."""
        return self.client.find_window(title_pattern="notepad")

    def get_editor_element(self, window_elem: IUIAutomationElement) -> Tuple[IUIAutomationElement, UIElement]:
        """
        Locate the main text editing canvas in Notepad.
        Supports both Windows 11 RichEditD2DPT and classic Edit controls.
        """
        # Try AutomationId first
        for auto_id in ("RichEditD2DPT", "15", "ContentControl"):
            try:
                return self.inspector.find_element(window_elem, automation_id=auto_id)
            except UIAElementNotFoundError:
                pass

        # Try Document or Edit control types
        for c_type in ("Document", "Edit"):
            try:
                return self.inspector.find_element(window_elem, control_type=c_type)
            except UIAElementNotFoundError:
                pass

        raise UIAElementNotFoundError("Could not locate text editor control in Notepad.")

    def set_content(self, text: str) -> UIActionResult:
        """Find Notepad and enter text into the document canvas."""
        win_elem, win_model = self.find_window()
        editor_elem, editor_model = self.get_editor_element(win_elem)
        return self.actions.set_value(
            editor_elem,
            value=text,
            target_name=editor_model.name or "Notepad Editor",
            app_name="Notepad",
        )

    def read_content(self) -> UIActionResult:
        """Find Notepad and read the current document canvas text."""
        win_elem, win_model = self.find_window()
        editor_elem, editor_model = self.get_editor_element(win_elem)
        return self.actions.read_text(
            editor_elem,
            target_name=editor_model.name or "Notepad Editor",
            app_name="Notepad",
        )
