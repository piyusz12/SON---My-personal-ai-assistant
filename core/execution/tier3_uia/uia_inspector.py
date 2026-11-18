# core/execution/tier3_uia/uia_inspector.py — Bounded UI Automation Tree Inspector
"""
Bounded UI Automation tree walker and element search engine.
Enforces max-depth, max-element caps, and search prioritization to protect system responsiveness.
"""
import logging
import time
from typing import Any, Dict, List, Optional, Tuple

from comtypes.gen.UIAutomationClient import (
    IUIAutomationElement,
    IUIAutomationTreeWalker,
    TreeScope_Children,
    TreeScope_Descendants,
    TreeScope_Subtree,
)

from core.execution.tier3_uia.uia_client import (
    CONTROL_NAME_TO_ID,
    UIAClient,
)
from core.execution.tier3_uia.uia_element import UIElement
from core.execution.tier3_uia.uia_errors import (
    UIAElementNotFoundError,
    UIAStaleElementError,
    UIAWindowNotFoundError,
)

logger = logging.getLogger(__name__)

DEFAULT_MAX_DEPTH = 6
DEFAULT_MAX_ELEMENTS = 150
DEFAULT_TIMEOUT_SECONDS = 10.0


class UIAInspector:
    """
    Scoped UI Automation inspector for Windows applications.
    Traverses control, content, and raw views with strict boundaries and caching.
    """

    def __init__(self, client: Optional[UIAClient] = None):
        self.client = client or UIAClient()
        self._element_cache: Dict[str, Tuple[float, UIElement]] = {}
        self._cache_ttl = 5.0  # Cache entries valid for 5 seconds

    def _is_cache_valid(self, cache_key: str) -> bool:
        if cache_key in self._element_cache:
            ts, _ = self._element_cache[cache_key]
            if time.time() - ts < self._cache_ttl:
                return True
            del self._element_cache[cache_key]
        return False

    def inspect_window_tree(
        self,
        window_elem: IUIAutomationElement,
        max_depth: int = DEFAULT_MAX_DEPTH,
        max_elements: int = DEFAULT_MAX_ELEMENTS,
        view_type: str = "control",
    ) -> List[UIElement]:
        """
        Perform a bounded walk of the application window subtree.
        Returns a flat list of normalized UIElement objects with parent relationships.
        """
        def _inspect():
            uia = self.client._get_uia()

            # Select appropriate walker
            if view_type == "content":
                walker: IUIAutomationTreeWalker = uia.ContentViewWalker
            elif view_type == "raw":
                walker = uia.RawViewWalker
            else:
                walker = uia.ControlViewWalker

            elements: List[UIElement] = []
            visited_count = 0

            def _walk(current: IUIAutomationElement, depth: int, parent_id: Optional[str]):
                nonlocal visited_count
                if depth > max_depth or visited_count >= max_elements or not current:
                    return

                model = self.client.raw_element_to_model(current)
                model.parent_reference = parent_id
                elements.append(model)
                visited_count += 1

                curr_id = model.automation_id or model.name or f"node_{visited_count}"

                # Walk first child
                child = walker.GetFirstChildElement(current)
                while child and visited_count < max_elements:
                    _walk(child, depth + 1, curr_id)
                    child = walker.GetNextSiblingElement(child)

            _walk(window_elem, depth=1, parent_id=None)
            return elements

        return self.client.execute_in_thread(_inspect)

    def find_element(
        self,
        window_elem: IUIAutomationElement,
        automation_id: Optional[str] = None,
        name: Optional[str] = None,
        control_type: Optional[str] = None,
        class_name: Optional[str] = None,
        max_depth: int = DEFAULT_MAX_DEPTH,
        timeout_seconds: float = DEFAULT_TIMEOUT_SECONDS,
    ) -> Tuple[IUIAutomationElement, UIElement]:
        """
        Locate a single target element inside an application window.
        Uses prioritized matching:
          1. AutomationId (deterministic)
          2. Exact Name / Label
          3. ControlType
          4. ClassName
        """
        start_time = time.perf_counter()

        def _find():
            uia = self.client._get_uia()
            walker = uia.ControlViewWalker

            # 1. Fast path: Direct condition matching with FindFirst if simple query
            if automation_id:
                cond = uia.CreatePropertyCondition(
                    30011,  # UIA_AutomationIdPropertyId
                    automation_id,
                )
                raw_match = window_elem.FindFirst(TreeScope_Descendants, cond)
                if raw_match:
                    model = self.client.raw_element_to_model(raw_match)
                    return raw_match, model

            if name and not control_type and not class_name:
                cond = uia.CreatePropertyCondition(
                    30005,  # UIA_NamePropertyId
                    name,
                )
                raw_match = window_elem.FindFirst(TreeScope_Descendants, cond)
                if raw_match:
                    model = self.client.raw_element_to_model(raw_match)
                    return raw_match, model

            # 2. Bounded Depth-First Tree Walk with full query matching
            match_elem = None
            match_model = None

            def _search_walk(current: IUIAutomationElement, depth: int):
                nonlocal match_elem, match_model
                if match_elem is not None or depth > max_depth or not current:
                    return

                # Check elapsed timeout
                if (time.perf_counter() - start_time) > timeout_seconds:
                    return

                model = self.client.raw_element_to_model(current)
                if model.matches_query(
                    automation_id=automation_id,
                    name=name,
                    control_type=control_type,
                    class_name=class_name,
                ):
                    match_elem = current
                    match_model = model
                    return

                child = walker.GetFirstChildElement(current)
                while child and match_elem is None:
                    _search_walk(child, depth + 1)
                    child = walker.GetNextSiblingElement(child)

            _search_walk(window_elem, depth=1)

            if match_elem is not None and match_model is not None:
                return match_elem, match_model

            query_desc = f"automation_id='{automation_id}', name='{name}', type='{control_type}', class='{class_name}'"
            raise UIAElementNotFoundError(f"Element not found in window matching {query_desc}")

        return self.client.execute_in_thread(_find)

    def find_all_elements(
        self,
        window_elem: IUIAutomationElement,
        control_type: Optional[str] = None,
        name: Optional[str] = None,
        max_elements: int = DEFAULT_MAX_ELEMENTS,
    ) -> List[Tuple[IUIAutomationElement, UIElement]]:
        """Find all elements within window matching control_type and/or name."""
        def _find_all():
            uia = self.client._get_uia()
            c_type_id = CONTROL_NAME_TO_ID.get(control_type.lower()) if control_type else None

            if c_type_id:
                cond = uia.CreatePropertyCondition(30003, c_type_id)  # UIA_ControlTypePropertyId
            else:
                cond = uia.CreateTrueCondition()

            raw_arr = window_elem.FindAll(TreeScope_Descendants, cond)
            if not raw_arr:
                return []

            results: List[Tuple[IUIAutomationElement, UIElement]] = []
            count = min(raw_arr.Length, max_elements)
            for i in range(count):
                elem = raw_arr.GetElement(i)
                model = self.client.raw_element_to_model(elem)
                if name and name.lower() not in model.name.lower():
                    continue
                results.append((elem, model))

            return results

        return self.client.execute_in_thread(_find_all)
