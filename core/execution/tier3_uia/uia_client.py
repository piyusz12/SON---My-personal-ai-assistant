# core/execution/tier3_uia/uia_client.py — Thread-Safe Windows UI Automation Client
"""
Thread-safe, asynchronous-friendly wrapper around Windows UIAutomationCore COM interfaces.
Maintains COM apartment integrity, bounded tree walking, and safe element extraction.
"""
import concurrent.futures
import logging
import threading
from typing import Any, Callable, Dict, List, Optional, Tuple

import comtypes
import comtypes.client
from comtypes.gen.UIAutomationClient import (
    CUIAutomation,
    IUIAutomation,
    IUIAutomationElement,
    TreeScope_Children,
    TreeScope_Descendants,
    TreeScope_Subtree,
)

from core.execution.tier3_uia.uia_element import BoundingBox, UIElement
from core.execution.tier3_uia.uia_errors import (
    UIAElementNotFoundError,
    UIAInitializationError,
    UIAStaleElementError,
    UIAWindowNotFoundError,
)

logger = logging.getLogger(__name__)

# Canonical Microsoft Windows UIAutomation Control Type IDs
CONTROL_TYPE_NAMES: Dict[int, str] = {
    50000: "Button",
    50001: "Calendar",
    50002: "CheckBox",
    50003: "ComboBox",
    50004: "Edit",
    50005: "Hyperlink",
    50006: "Image",
    50007: "ListItem",
    50008: "List",
    50009: "Menu",
    50010: "MenuBar",
    50011: "MenuItem",
    50012: "ProgressBar",
    50013: "RadioButton",
    50014: "ScrollBar",
    50015: "Slider",
    50016: "Spinner",
    50017: "StatusBar",
    50018: "Tab",
    50019: "TabItem",
    50020: "Text",
    50021: "ToolBar",
    50022: "ToolTip",
    50023: "Tree",
    50024: "TreeItem",
    50025: "Custom",
    50026: "Group",
    50027: "Thumb",
    50028: "DataGrid",
    50029: "DataItem",
    50030: "Document",
    50031: "SplitButton",
    50032: "Window",
    50033: "Pane",
    50034: "Header",
    50035: "HeaderItem",
    50036: "Table",
    50037: "TitleBar",
    50038: "Separator",
}

CONTROL_NAME_TO_ID: Dict[str, int] = {v.lower(): k for k, v in CONTROL_TYPE_NAMES.items()}

# Canonical Microsoft Windows UIAutomation Pattern IDs
PATTERN_NAMES: Dict[int, str] = {
    10000: "Invoke",
    10001: "Selection",
    10002: "Value",
    10003: "RangeValue",
    10004: "Scroll",
    10005: "ExpandCollapse",
    10006: "Grid",
    10007: "GridItem",
    10008: "MultipleView",
    10009: "Window",
    10010: "SelectionItem",
    10011: "Dock",
    10012: "Table",
    10013: "TableItem",
    10014: "Text",
    10015: "Toggle",
    10016: "Transform",
    10017: "ScrollItem",
}

PATTERN_NAME_TO_ID: Dict[str, int] = {v.lower(): k for k, v in PATTERN_NAMES.items()}


class UIAClient:
    """
    Dedicated thread-safe Windows UI Automation client.
    Executes COM calls inside an STA worker thread pool to protect asyncio event loops.
    """

    def __init__(self, max_workers: int = 1):
        self._executor = concurrent.futures.ThreadPoolExecutor(
            max_workers=max_workers,
            thread_name_prefix="UIAWorker",
        )
        self._local = threading.local()

    def _get_uia(self) -> IUIAutomation:
        """Retrieve thread-local initialized IUIAutomation instance."""
        if not hasattr(self._local, "uia") or self._local.uia is None:
            try:
                comtypes.CoInitialize()
                self._local.uia = comtypes.client.CreateObject(
                    CUIAutomation,
                    interface=IUIAutomation,
                )
            except Exception as e:
                raise UIAInitializationError(f"Failed to initialize UIAutomationCore COM: {e}") from e
        return self._local.uia

    def execute_in_thread(self, func: Callable[..., Any], *args: Any, **kwargs: Any) -> Any:
        """Submit a synchronous COM UI Automation task to the worker thread."""
        future = self._executor.submit(func, *args, **kwargs)
        return future.result()

    async def execute_async(self, func: Callable[..., Any], *args: Any, **kwargs: Any) -> Any:
        """Asynchronously dispatch UI Automation call to the dedicated worker."""
        import asyncio
        loop = asyncio.get_running_loop()
        return await loop.run_in_executor(self._executor, func, *args, **kwargs)

    # ── Element Inspection & Extraction ──────────────────────────────

    def raw_element_to_model(self, elem: IUIAutomationElement) -> UIElement:
        """Safely extract accessible properties from an IUIAutomationElement COM object."""
        if not elem:
            return UIElement()

        try:
            name = str(elem.CurrentName or "")
        except Exception:
            name = ""

        try:
            auto_id = str(elem.CurrentAutomationId or "")
        except Exception:
            auto_id = ""

        try:
            class_name = str(elem.CurrentClassName or "")
        except Exception:
            class_name = ""

        try:
            c_type_id = int(elem.CurrentControlType)
            c_type = CONTROL_TYPE_NAMES.get(c_type_id, f"Control_{c_type_id}")
        except Exception:
            c_type = "Unknown"

        try:
            rect = elem.CurrentBoundingRectangle
            bbox = BoundingBox(
                left=int(rect.left),
                top=int(rect.top),
                right=int(rect.right),
                bottom=int(rect.bottom),
                width=max(0, int(rect.right - rect.left)),
                height=max(0, int(rect.bottom - rect.top)),
            )
        except Exception:
            bbox = BoundingBox()

        try:
            is_enabled = bool(elem.CurrentIsEnabled)
        except Exception:
            is_enabled = True

        try:
            is_offscreen = bool(elem.CurrentIsOffscreen)
        except Exception:
            is_offscreen = False

        try:
            has_focus = bool(elem.CurrentHasKeyboardFocus)
        except Exception:
            has_focus = False

        try:
            pid = int(elem.CurrentProcessId)
        except Exception:
            pid = 0

        try:
            hwnd = int(elem.CurrentNativeWindowHandle)
        except Exception:
            hwnd = 0

        try:
            runtime_id = str(list(elem.GetRuntimeId() or []))
        except Exception:
            runtime_id = None

        # Inspect supported patterns safely
        supported_patterns: List[str] = []
        for pat_id, pat_name in PATTERN_NAMES.items():
            try:
                pat_ptr = elem.GetCurrentPattern(pat_id)
                if pat_ptr:
                    supported_patterns.append(pat_name)
            except Exception:
                continue

        return UIElement(
            runtime_id=runtime_id,
            name=name,
            automation_id=auto_id,
            class_name=class_name,
            control_type=c_type,
            bounding_rectangle=bbox,
            is_enabled=is_enabled,
            is_offscreen=is_offscreen,
            has_keyboard_focus=has_focus,
            process_id=pid,
            native_window_handle=hwnd,
            supported_patterns=supported_patterns,
        )

    # ── Top-Level Window Operations ──────────────────────────────────

    def get_root_element(self) -> IUIAutomationElement:
        """Retrieve Desktop root element."""
        uia = self._get_uia()
        return uia.GetRootElement()

    def list_windows(self) -> List[UIElement]:
        """Enumerate all top-level application windows on the desktop."""
        def _list():
            uia = self._get_uia()
            root = uia.GetRootElement()
            true_cond = uia.CreateTrueCondition()
            children = root.FindAll(TreeScope_Children, true_cond)
            if not children:
                return []

            windows: List[UIElement] = []
            count = children.Length
            for i in range(count):
                elem = children.GetElement(i)
                model = self.raw_element_to_model(elem)
                # Keep non-empty windows with valid handles or dimensions
                if model.native_window_handle != 0 and model.name.strip():
                    windows.append(model)
            return windows

        return self.execute_in_thread(_list)

    def find_window(
        self,
        title_pattern: Optional[str] = None,
        automation_id: Optional[str] = None,
        class_name: Optional[str] = None,
        process_id: Optional[int] = None,
    ) -> Tuple[IUIAutomationElement, UIElement]:
        """
        Locate a specific top-level window by title, automation_id, class, or process.
        Returns tuple of (raw_com_element, model).
        """
        def _find():
            uia = self._get_uia()
            root = uia.GetRootElement()
            true_cond = uia.CreateTrueCondition()
            children = root.FindAll(TreeScope_Children, true_cond)
            if not children:
                raise UIAWindowNotFoundError("No top-level windows found on desktop.")

            count = children.Length
            for i in range(count):
                elem = children.GetElement(i)
                model = self.raw_element_to_model(elem)

                # Filter checks
                if process_id and model.process_id != process_id:
                    continue
                if class_name and model.class_name.lower() != class_name.lower():
                    continue
                if automation_id and model.automation_id != automation_id:
                    continue
                if title_pattern:
                    clean_pat = title_pattern.lower().strip()
                    if clean_pat not in model.name.lower():
                        continue

                return elem, model

            raise UIAWindowNotFoundError(
                f"Window not found matching title='{title_pattern}', id='{automation_id}', pid={process_id}"
            )

        return self.execute_in_thread(_find)

    def shutdown(self):
        """Cleanly terminate worker threads."""
        self._executor.shutdown(wait=True)
