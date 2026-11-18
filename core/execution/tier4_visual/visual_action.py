# core/execution/tier4_visual/visual_action.py — Controlled Visual Input Service
"""
Controlled physical input execution service for Visual Computer Use in SON V3.
Enforces coordinate bounding, target validation, and deliberate input timeouts.
"""
import ctypes
import logging
import time
from typing import Dict, List, Optional, Tuple
from pydantic import BaseModel
import pyautogui

from core.execution.tier4_visual.coordinate_mapper import (
    CoordinateMapper,
    WindowGeometry,
)
from core.execution.tier4_visual.screen_observer import VisualObservation
from core.execution.tier4_visual.visual_errors import (
    InvalidCoordinatesError,
    VisualActionExecutionError,
)
from core.execution.tier4_visual.visual_grounder import VisualTargetProposal

logger = logging.getLogger(__name__)

# Configure pyautogui safety
pyautogui.FAILSAFE = True
pyautogui.PAUSE = 0.05

# Approved key combinations for GUI automation
APPROVED_KEYS = {
    "enter", "return", "tab", "escape", "esc", "backspace", "delete",
    "up", "down", "left", "right", "home", "end", "pageup", "pagedown",
    "space", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12",
}

APPROVED_HOTKEYS = {
    ("ctrl", "s"),
    ("ctrl", "o"),
    ("ctrl", "n"),
    ("ctrl", "c"),
    ("ctrl", "v"),
    ("ctrl", "a"),
    ("ctrl", "z"),
    ("ctrl", "f"),
    ("alt", "f4"),
}


class VisualActionResult(BaseModel):
    """Execution report for a physical visual action."""
    success: bool
    action_type: str
    target_description: str
    desktop_coordinates: Tuple[int, int]
    duration_ms: float
    error: Optional[str] = None


class VisualActionExecutor:
    """Executes validated visual actions via controlled OS mouse and keyboard events."""

    def __init__(self, mapper: Optional[CoordinateMapper] = None):
        self.mapper = mapper or CoordinateMapper()

    def resolve_and_validate_point(
        self,
        observation: VisualObservation,
        proposal: VisualTargetProposal,
    ) -> Tuple[int, int]:
        """
        Calculate safe desktop coordinates for a visual proposal
        and strictly validate that the point lies within bounds.
        """
        bbox = proposal.bounding_box
        safe_x, safe_y = self.mapper.calculate_safe_click_point(
            bbox_x=bbox.left,
            bbox_y=bbox.top,
            bbox_w=bbox.width,
            bbox_h=bbox.height,
        )

        desktop_x, desktop_y = self.mapper.map_screenshot_to_desktop(
            pixel_x=safe_x,
            pixel_y=safe_y,
            shot_width=observation.image_width,
            shot_height=observation.image_height,
            capture_left=observation.capture_left,
            capture_top=observation.capture_top,
            capture_width=observation.capture_width,
            capture_height=observation.capture_height,
        )

        target_geom = None
        if observation.target_hwnd:
            target_geom = self.mapper.get_window_geometry(observation.target_hwnd)

        # Validate bounds
        self.mapper.validate_screen_point(desktop_x, desktop_y, target_window=target_geom)
        return desktop_x, desktop_y

    def execute_click(
        self,
        observation: VisualObservation,
        proposal: VisualTargetProposal,
    ) -> VisualActionResult:
        """Click on the validated target coordinates."""
        start = time.perf_counter()
        try:
            dx, dy = self.resolve_and_validate_point(observation, proposal)
            logger.info(f"[VisualAction] Clicking '{proposal.target_description}' at desktop ({dx}, {dy})")
            pyautogui.click(dx, dy)
            duration = (time.perf_counter() - start) * 1000.0
            return VisualActionResult(
                success=True,
                action_type="click",
                target_description=proposal.target_description,
                desktop_coordinates=(dx, dy),
                duration_ms=duration,
            )
        except Exception as e:
            duration = (time.perf_counter() - start) * 1000.0
            return VisualActionResult(
                success=False,
                action_type="click",
                target_description=proposal.target_description,
                desktop_coordinates=(0, 0),
                duration_ms=duration,
                error=str(e),
            )

    def execute_double_click(
        self,
        observation: VisualObservation,
        proposal: VisualTargetProposal,
    ) -> VisualActionResult:
        """Double-click on the validated target coordinates."""
        start = time.perf_counter()
        try:
            dx, dy = self.resolve_and_validate_point(observation, proposal)
            logger.info(f"[VisualAction] Double-clicking '{proposal.target_description}' at desktop ({dx}, {dy})")
            pyautogui.doubleClick(dx, dy)
            duration = (time.perf_counter() - start) * 1000.0
            return VisualActionResult(
                success=True,
                action_type="double_click",
                target_description=proposal.target_description,
                desktop_coordinates=(dx, dy),
                duration_ms=duration,
            )
        except Exception as e:
            duration = (time.perf_counter() - start) * 1000.0
            return VisualActionResult(
                success=False,
                action_type="double_click",
                target_description=proposal.target_description,
                desktop_coordinates=(0, 0),
                duration_ms=duration,
                error=str(e),
            )

    def execute_type_text(
        self,
        observation: VisualObservation,
        proposal: VisualTargetProposal,
        text: str,
        clear_first: bool = False,
    ) -> VisualActionResult:
        """Click on the target text field to focus it, then type the specified text."""
        start = time.perf_counter()
        try:
            dx, dy = self.resolve_and_validate_point(observation, proposal)
            logger.info(f"[VisualAction] Typing text into '{proposal.target_description}' at desktop ({dx}, {dy})")

            # 1. Focus element
            pyautogui.click(dx, dy)
            time.sleep(0.05)

            # 2. Optionally clear existing content
            if clear_first:
                pyautogui.hotkey("ctrl", "a")
                pyautogui.press("backspace")
                time.sleep(0.02)

            # 3. Enter text
            pyautogui.write(text, interval=0.005)
            duration = (time.perf_counter() - start) * 1000.0
            return VisualActionResult(
                success=True,
                action_type="type_text",
                target_description=proposal.target_description,
                desktop_coordinates=(dx, dy),
                duration_ms=duration,
            )
        except Exception as e:
            duration = (time.perf_counter() - start) * 1000.0
            return VisualActionResult(
                success=False,
                action_type="type_text",
                target_description=proposal.target_description,
                desktop_coordinates=(0, 0),
                duration_ms=duration,
                error=str(e),
            )

    def execute_hotkey(self, key1: str, key2: str) -> VisualActionResult:
        """Trigger an approved keyboard hotkey combination."""
        start = time.perf_counter()
        k1 = key1.lower().strip()
        k2 = key2.lower().strip()
        if (k1, k2) not in APPROVED_HOTKEYS:
            return VisualActionResult(
                success=False,
                action_type="hotkey",
                target_description=f"{k1}+{k2}",
                desktop_coordinates=(0, 0),
                duration_ms=0.0,
                error=f"Hotkey ({k1}, {k2}) is not in the approved hotkey allowlist.",
            )

        try:
            pyautogui.hotkey(k1, k2)
            duration = (time.perf_counter() - start) * 1000.0
            return VisualActionResult(
                success=True,
                action_type="hotkey",
                target_description=f"{k1}+{k2}",
                desktop_coordinates=(0, 0),
                duration_ms=duration,
            )
        except Exception as e:
            duration = (time.perf_counter() - start) * 1000.0
            return VisualActionResult(
                success=False,
                action_type="hotkey",
                target_description=f"{k1}+{k2}",
                desktop_coordinates=(0, 0),
                duration_ms=duration,
                error=str(e),
            )

    def execute_scroll(
        self,
        observation: VisualObservation,
        proposal: VisualTargetProposal,
        clicks: int = -5,
    ) -> VisualActionResult:
        """Scroll mouse wheel over target control."""
        start = time.perf_counter()
        try:
            dx, dy = self.resolve_and_validate_point(observation, proposal)
            pyautogui.scroll(clicks, x=dx, y=dy)
            duration = (time.perf_counter() - start) * 1000.0
            return VisualActionResult(
                success=True,
                action_type="scroll",
                target_description=proposal.target_description,
                desktop_coordinates=(dx, dy),
                duration_ms=duration,
            )
        except Exception as e:
            duration = (time.perf_counter() - start) * 1000.0
            return VisualActionResult(
                success=False,
                action_type="scroll",
                target_description=proposal.target_description,
                desktop_coordinates=(0, 0),
                duration_ms=duration,
                error=str(e),
            )
