# core/execution/tier3_uia/adapters/explorer.py — Windows File Explorer Automation Adapter
"""
High-reliability UI Automation adapter for Windows File Explorer.
Inspects navigation controls, active folder paths, and file list views.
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


class FileExplorerAdapter:
    """Automates File Explorer inspection via structured UI Automation."""

    def __init__(
        self,
        client: Optional[UIAClient] = None,
        inspector: Optional[UIAInspector] = None,
        actions: Optional[UIAActions] = None,
    ):
        self.client = client or UIAClient()
        self.inspector = inspector or UIAInspector(client=self.client)
        self.actions = actions or UIAActions(client=self.client)

    def find_window(self, title_pattern: Optional[str] = None) -> Tuple[IUIAutomationElement, UIElement]:
        """Locate open File Explorer window (class 'CabinetWClass')."""
        try:
            return self.client.find_window(title_pattern=title_pattern, class_name="CabinetWClass")
        except Exception:
            return self.client.find_window(title_pattern=title_pattern or "File Explorer")

    def get_address_bar(self, window_elem: IUIAutomationElement) -> Tuple[IUIAutomationElement, UIElement]:
        """Locate address bar or breadcrumb bar in Explorer window."""
        # Windows 11 address bar often has automation_id 'AddressBandRoot' or control_type 'ToolBar'
        for auto_id in ("AddressBandRoot", "BreadcrumbParent", "ProgressBar"):
            try:
                return self.inspector.find_element(window_elem, automation_id=auto_id)
            except UIAElementNotFoundError:
                pass

        try:
            return self.inspector.find_element(window_elem, control_type="ToolBar", name="Address")
        except UIAElementNotFoundError:
            pass

        raise UIAElementNotFoundError("Could not locate Address Bar in File Explorer.")

    def read_current_location(self) -> str:
        """Inspect Explorer window and return current folder location."""
        win_elem, win_model = self.find_window()
        # Title of File Explorer usually matches current folder name
        return win_model.name.replace(" - File Explorer", "").strip()
