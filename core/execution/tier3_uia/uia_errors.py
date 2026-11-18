# core/execution/tier3_uia/uia_errors.py — UI Automation Exception Hierarchy
"""
Structured exceptions for Windows UI Automation in SON V3.
"""


class UIAError(Exception):
    """Base exception for all UI Automation failures."""
    pass


class UIAInitializationError(UIAError):
    """Raised when UIAutomationCore COM interface cannot be initialized."""
    pass


class UIAWindowNotFoundError(UIAError):
    """Raised when the specified application window cannot be found."""
    pass


class UIAElementNotFoundError(UIAError):
    """Raised when a control element cannot be located in the UI tree."""
    pass


class UIAStaleElementError(UIAError):
    """Raised when an element reference is no longer valid or application closed."""
    pass


class UIAUnsupportedPatternError(UIAError):
    """Raised when a requested pattern is not supported by the element."""
    pass


class UIAActionTimeoutError(UIAError):
    """Raised when a UI Automation operation times out."""
    pass


class UIAActionExecutionError(UIAError):
    """Raised when a pattern method execution fails."""
    pass
