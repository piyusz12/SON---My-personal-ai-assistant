# core/execution/tier4_visual/coordinate_mapper.py — DPI-Aware Multi-Monitor Coordinate Mapper
"""
DPI-aware and multi-monitor coordinate mapping system for Windows 11.
Converts screenshot pixels, window-relative coordinates, and bounding boxes into
validated physical Win32 desktop cursor coordinates.
"""
import ctypes
from ctypes import wintypes
import logging
from typing import Dict, Optional, Tuple
from pydantic import BaseModel, Field

from core.execution.tier4_visual.visual_errors import InvalidCoordinatesError

logger = logging.getLogger(__name__)

user32 = ctypes.windll.user32

# System metrics constants
SM_XVIRTUALSCREEN = 76
SM_YVIRTUALSCREEN = 77
SM_CXVIRTUALSCREEN = 78
SM_CYVIRTUALSCREEN = 79


class VirtualScreenMetrics(BaseModel):
    """Bounds of the virtual multi-monitor desktop."""
    left: int
    top: int
    width: int
    height: int

    @property
    def right(self) -> int:
        return self.left + self.width

    @property
    def bottom(self) -> int:
        return self.top + self.height


class WindowGeometry(BaseModel):
    """Physical bounding geometry of an application window."""
    hwnd: int
    left: int
    top: int
    width: int
    height: int
    dpi: int = 96
    scaling_factor: float = 1.0

    @property
    def right(self) -> int:
        return self.left + self.width

    @property
    def bottom(self) -> int:
        return self.top + self.height

    def contains_point(self, x: int, y: int) -> bool:
        """Check if point is strictly inside window bounds."""
        return (self.left <= x <= self.right) and (self.top <= y <= self.bottom)


class CoordinateMapper:
    """
    Transforms and validates screen coordinates across DPI scaling factors,
    multiple displays, and window-relative bounding boxes.
    """

    @staticmethod
    def get_virtual_screen_metrics() -> VirtualScreenMetrics:
        """Query Win32 virtual screen bounds (accounts for negative origin on multi-monitor)."""
        x = user32.GetSystemMetrics(SM_XVIRTUALSCREEN)
        y = user32.GetSystemMetrics(SM_YVIRTUALSCREEN)
        w = user32.GetSystemMetrics(SM_CXVIRTUALSCREEN)
        h = user32.GetSystemMetrics(SM_CYVIRTUALSCREEN)
        return VirtualScreenMetrics(left=x, top=y, width=w, height=h)

    @staticmethod
    def get_window_geometry(hwnd: int) -> WindowGeometry:
        """Query physical bounding rectangle and DPI for a window handle."""
        if not hwnd or not user32.IsWindow(hwnd):
            raise InvalidCoordinatesError(f"Invalid or closed window handle: {hwnd}")

        rect = wintypes.RECT()
        if not user32.GetWindowRect(hwnd, ctypes.byref(rect)):
            raise InvalidCoordinatesError(f"Failed to query GetWindowRect for HWND {hwnd}")

        left = int(rect.left)
        top = int(rect.top)
        width = max(0, int(rect.right - rect.left))
        height = max(0, int(rect.bottom - rect.top))

        # Query per-monitor DPI for window (Windows 10 1607+)
        dpi = 96
        try:
            dpi = user32.GetDpiForWindow(hwnd) or 96
        except Exception:
            dpi = 96

        scaling = dpi / 96.0

        return WindowGeometry(
            hwnd=hwnd,
            left=left,
            top=top,
            width=width,
            height=height,
            dpi=dpi,
            scaling_factor=scaling,
        )

    def map_screenshot_to_desktop(
        self,
        pixel_x: int,
        pixel_y: int,
        shot_width: int,
        shot_height: int,
        capture_left: int,
        capture_top: int,
        capture_width: int,
        capture_height: int,
    ) -> Tuple[int, int]:
        """
        Map a pixel coordinate within a downscaled or native screenshot
        to physical desktop screen coordinates.
        """
        if shot_width <= 0 or shot_height <= 0:
            raise InvalidCoordinatesError(f"Invalid screenshot dimensions: {shot_width}x{shot_height}")

        # Compute scaling ratio between screenshot and capture region
        scale_x = capture_width / float(shot_width)
        scale_y = capture_height / float(shot_height)

        desktop_x = int(capture_left + (pixel_x * scale_x))
        desktop_y = int(capture_top + (pixel_y * scale_y))

        return desktop_x, desktop_y

    def map_window_relative_to_desktop(
        self,
        rel_x: int,
        rel_y: int,
        window: WindowGeometry,
    ) -> Tuple[int, int]:
        """Map window-relative coordinate to physical screen coordinate."""
        desktop_x = window.left + rel_x
        desktop_y = window.top + rel_y
        return desktop_x, desktop_y

    def calculate_safe_click_point(
        self,
        bbox_x: int,
        bbox_y: int,
        bbox_w: int,
        bbox_h: int,
        inset_pct: float = 0.15,
    ) -> Tuple[int, int]:
        """
        Calculate safe target point inside bounding box.
        Applies configurable margin inset to avoid clicking borders or adjacent elements.
        """
        if bbox_w <= 0 or bbox_h <= 0:
            raise InvalidCoordinatesError(f"Invalid bounding box size: {bbox_w}x{bbox_h}")

        inset_x = int(bbox_w * inset_pct)
        inset_y = int(bbox_h * inset_pct)

        safe_min_x = bbox_x + inset_x
        safe_max_x = bbox_x + bbox_w - inset_x
        safe_min_y = bbox_y + inset_y
        safe_max_y = bbox_y + bbox_h - inset_y

        center_x = (safe_min_x + safe_max_x) // 2
        center_y = (safe_min_y + safe_max_y) // 2

        return center_x, center_y

    def validate_screen_point(
        self,
        x: int,
        y: int,
        target_window: Optional[WindowGeometry] = None,
    ):
        """
        Enforce strict safety bounds on proposed click/input coordinates:
        1. Must lie within the virtual desktop boundaries.
        2. If a target window is specified, coordinates MUST lie inside that window.
        """
        v_metrics = self.get_virtual_screen_metrics()
        if not (v_metrics.left <= x < v_metrics.right and v_metrics.top <= y < v_metrics.bottom):
            raise InvalidCoordinatesError(
                f"Coordinates ({x}, {y}) are outside virtual desktop bounds "
                f"[{v_metrics.left}, {v_metrics.top}, {v_metrics.right}, {v_metrics.bottom}]."
            )

        if target_window:
            if not target_window.contains_point(x, y):
                raise InvalidCoordinatesError(
                    f"Coordinates ({x}, {y}) escape target window (HWND {target_window.hwnd}) "
                    f"bounds [{target_window.left}, {target_window.top}, {target_window.right}, {target_window.bottom}]."
                )
