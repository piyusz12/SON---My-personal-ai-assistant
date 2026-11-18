# core/execution/tier3_uia/adapters/__init__.py — Application UIA Adapters
"""
Application-specific UI Automation adapters for high-value Windows workflows.
"""
from core.execution.tier3_uia.adapters.notepad import NotepadAdapter
from core.execution.tier3_uia.adapters.calculator import CalculatorAdapter
from core.execution.tier3_uia.adapters.explorer import FileExplorerAdapter

__all__ = [
    "NotepadAdapter",
    "CalculatorAdapter",
    "FileExplorerAdapter",
]
