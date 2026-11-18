# core/execution/tier3_uia/uia_element.py — Normalized UI Element Representation
"""
Normalized, safe Pydantic-compatible representation of a Windows UI Automation element.
"""
from typing import Any, Dict, List, Optional
from pydantic import BaseModel, Field


class BoundingBox(BaseModel):
    left: int = 0
    top: int = 0
    right: int = 0
    bottom: int = 0
    width: int = 0
    height: int = 0

    @property
    def center_x(self) -> int:
        return self.left + self.width // 2

    @property
    def center_y(self) -> int:
        return self.top + self.height // 2


class UIElement(BaseModel):
    """
    Normalized representation of a UI Automation element.
    Safe for serialization and cross-process IPC reporting.
    """
    runtime_id: Optional[str] = None
    name: str = ""
    automation_id: str = ""
    class_name: str = ""
    control_type: str = "Unknown"
    bounding_rectangle: BoundingBox = Field(default_factory=BoundingBox)
    is_enabled: bool = True
    is_offscreen: bool = False
    has_keyboard_focus: bool = False
    process_id: int = 0
    native_window_handle: int = 0
    supported_patterns: List[str] = Field(default_factory=list)
    parent_reference: Optional[str] = None
    child_count: int = 0

    def matches_query(
        self,
        automation_id: Optional[str] = None,
        name: Optional[str] = None,
        control_type: Optional[str] = None,
        class_name: Optional[str] = None,
    ) -> bool:
        """Evaluate if element matches query attributes using standard priority."""
        if automation_id and self.automation_id.strip() != automation_id.strip():
            return False
        if name and self.name.strip().lower() != name.strip().lower():
            return False
        if control_type and self.control_type.strip().lower() != control_type.strip().lower():
            return False
        if class_name and self.class_name.strip().lower() != class_name.strip().lower():
            return False
        return True


class UIActionResult(BaseModel):
    """Structured result of a UI Automation action."""
    success: bool
    action_id: str
    application: str = ""
    target_element: Optional[str] = None
    action_type: str
    previous_state: Optional[Dict[str, Any]] = None
    resulting_state: Optional[Dict[str, Any]] = None
    verification_status: str = "UNVERIFIED"
    failure_reason: Optional[str] = None
    duration_ms: float = 0.0
