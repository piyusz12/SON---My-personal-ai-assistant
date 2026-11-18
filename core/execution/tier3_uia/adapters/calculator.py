# core/execution/tier3_uia/adapters/calculator.py — Windows Calculator Automation Adapter
"""
High-reliability UI Automation adapter for Windows Calculator.
Supports number entry, operator invocation, and result display reading.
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

CALCULATOR_BUTTON_IDS = {
    "0": "num0Button",
    "1": "num1Button",
    "2": "num2Button",
    "3": "num3Button",
    "4": "num4Button",
    "5": "num5Button",
    "6": "num6Button",
    "7": "num7Button",
    "8": "num8Button",
    "9": "num9Button",
    "+": "plusButton",
    "-": "minusButton",
    "*": "multiplyButton",
    "/": "divideButton",
    "=": "equalButton",
    "clear": "clearButton",
}


class CalculatorAdapter:
    """Automates Calculator operations via structured UI Automation."""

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
        """Locate open Calculator window."""
        return self.client.find_window(title_pattern="calculator")

    def click_button(self, symbol_or_name: str) -> UIActionResult:
        """Click a button by symbol ('1', '+', '=') or name."""
        win_elem, win_model = self.find_window()
        auto_id = CALCULATOR_BUTTON_IDS.get(symbol_or_name.lower())

        btn_elem = None
        btn_model = None

        if auto_id:
            try:
                btn_elem, btn_model = self.inspector.find_element(win_elem, automation_id=auto_id)
            except UIAElementNotFoundError:
                pass

        if not btn_elem:
            # Fallback to button by Name
            btn_elem, btn_model = self.inspector.find_element(win_elem, name=symbol_or_name, control_type="Button")

        return self.actions.invoke_button(
            btn_elem,
            target_name=btn_model.name or symbol_or_name,
            app_name="Calculator",
        )

    def read_result(self) -> str:
        """Read the value currently displayed in the Calculator result area."""
        win_elem, win_model = self.find_window()

        # Windows 11 Calculator display automationId is 'CalculatorResults'
        try:
            elem, model = self.inspector.find_element(win_elem, automation_id="CalculatorResults")
            res_text = model.name
            # Format typically: "Display is 42"
            if "Display is" in res_text:
                return res_text.replace("Display is", "").strip()
            return res_text.strip()
        except UIAElementNotFoundError:
            pass

        # Fallback to reading Text / Edit controls
        elements = self.inspector.find_all_elements(win_elem, control_type="Text")
        for elem, model in elements:
            if "display is" in model.name.lower():
                return model.name.lower().replace("display is", "").strip()

        return "Unknown"
