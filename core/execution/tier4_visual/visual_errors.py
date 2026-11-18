# core/execution/tier4_visual/visual_errors.py — Visual Automation Exception Hierarchy
"""
Structured exceptions for Visual Computer Use in SON V3.
"""


class VisualError(Exception):
    """Base exception for all Visual Computer Use failures."""
    pass


class ScreenCaptureError(VisualError):
    """Raised when screen or window capture fails."""
    pass


class OCRError(VisualError):
    """Raised when text detection or OCR processing fails."""
    pass


class VisualGroundingError(VisualError):
    """Raised when visual grounding fails to locate the requested control."""
    pass


class InvalidCoordinatesError(VisualError):
    """Raised when proposed coordinates are out of bounds or outside target window."""
    pass


class StaleVisualObservationError(VisualError):
    """Raised when a screenshot or window geometry is older than the allowed threshold."""
    pass


class VisualActionExecutionError(VisualError):
    """Raised when physical input execution fails."""
    pass


class ActionVerificationError(VisualError):
    """Raised when post-action verification fails to observe expected state changes."""
    pass
