# core/execution/tier4_visual/screen_observer.py — Screen & Window Observation Engine
"""
Desktop & Window Observation Service for Visual Computer Use in SON V3.
Captures windows and screen regions using mss and Win32 geometry without leaking memory.
"""
import io
import logging
import time
from typing import Dict, Optional, Tuple
from PIL import Image
from pydantic import BaseModel, Field
import mss

from core.execution.tier4_visual.coordinate_mapper import (
    CoordinateMapper,
    WindowGeometry,
)
from core.execution.tier4_visual.visual_errors import ScreenCaptureError

logger = logging.getLogger(__name__)


class VisualObservation(BaseModel):
    """Immutable metadata snapshot of a captured screen or window."""
    observation_id: str
    timestamp: float
    capture_scope: str  # "window", "monitor", "virtual_desktop"
    capture_left: int
    capture_top: int
    capture_width: int
    capture_height: int
    image_width: int
    image_height: int
    image_bytes: bytes = Field(repr=False)
    target_hwnd: Optional[int] = None
    target_window_title: Optional[str] = None
    dpi: int = 96
    scaling_factor: float = 1.0

    def is_stale(self, max_age_seconds: float = 3.0) -> bool:
        """Check whether observation is too old to safely act upon."""
        return (time.time() - self.timestamp) > max_age_seconds

    def to_pil_image(self) -> Image.Image:
        """Convert in-memory bytes to PIL Image."""
        return Image.open(io.BytesIO(self.image_bytes))


class ScreenObserver:
    """Observes desktop and application state with memory bounding."""

    def __init__(self, mapper: Optional[CoordinateMapper] = None):
        self.mapper = mapper or CoordinateMapper()

    def capture_window(
        self,
        hwnd: int,
        window_title: Optional[str] = None,
        max_dimension: int = 1280,
    ) -> VisualObservation:
        """
        Capture the specific bounding region of an application window.
        Stores compressed JPEG in memory without persisting to disk.
        """
        geom: WindowGeometry = self.mapper.get_window_geometry(hwnd)
        if geom.width <= 0 or geom.height <= 0:
            raise ScreenCaptureError(f"Cannot capture window with zero area: {geom.width}x{geom.height}")

        try:
            with mss.mss() as sct:
                monitor = {
                    "left": geom.left,
                    "top": geom.top,
                    "width": geom.width,
                    "height": geom.height,
                }
                shot = sct.grab(monitor)
                img = Image.frombytes("RGB", shot.size, shot.bgra, "raw", "BGRX")

            orig_w, orig_h = img.size
            if max(orig_w, orig_h) > max_dimension:
                ratio = max_dimension / float(max(orig_w, orig_h))
                new_size = (int(orig_w * ratio), int(orig_h * ratio))
                img = img.resize(new_size, resample=Image.Resampling.LANCZOS)

            buf = io.BytesIO()
            img.save(buf, format="JPEG", quality=85)
            img_bytes = buf.getvalue()

            obs_id = f"obs_win_{hwnd}_{int(time.time()*1000)}"
            return VisualObservation(
                observation_id=obs_id,
                timestamp=time.time(),
                capture_scope="window",
                capture_left=geom.left,
                capture_top=geom.top,
                capture_width=geom.width,
                capture_height=geom.height,
                image_width=img.width,
                image_height=img.height,
                image_bytes=img_bytes,
                target_hwnd=hwnd,
                target_window_title=window_title,
                dpi=geom.dpi,
                scaling_factor=geom.scaling_factor,
            )
        except Exception as e:
            raise ScreenCaptureError(f"Failed to capture window HWND {hwnd}: {e}") from e

    def capture_virtual_desktop(self, max_dimension: int = 1280) -> VisualObservation:
        """Capture the entire virtual desktop spanning all connected monitors."""
        v_metrics = self.mapper.get_virtual_screen_metrics()

        try:
            with mss.mss() as sct:
                monitor = {
                    "left": v_metrics.left,
                    "top": v_metrics.top,
                    "width": v_metrics.width,
                    "height": v_metrics.height,
                }
                shot = sct.grab(monitor)
                img = Image.frombytes("RGB", shot.size, shot.bgra, "raw", "BGRX")

            orig_w, orig_h = img.size
            if max(orig_w, orig_h) > max_dimension:
                ratio = max_dimension / float(max(orig_w, orig_h))
                new_size = (int(orig_w * ratio), int(orig_h * ratio))
                img = img.resize(new_size, resample=Image.Resampling.LANCZOS)

            buf = io.BytesIO()
            img.save(buf, format="JPEG", quality=80)
            img_bytes = buf.getvalue()

            obs_id = f"obs_vdesk_{int(time.time()*1000)}"
            return VisualObservation(
                observation_id=obs_id,
                timestamp=time.time(),
                capture_scope="virtual_desktop",
                capture_left=v_metrics.left,
                capture_top=v_metrics.top,
                capture_width=v_metrics.width,
                capture_height=v_metrics.height,
                image_width=img.width,
                image_height=img.height,
                image_bytes=img_bytes,
            )
        except Exception as e:
            raise ScreenCaptureError(f"Failed to capture virtual desktop: {e}") from e
