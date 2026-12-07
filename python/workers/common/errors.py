"""Structured error hierarchy mapped cleanly onto SON Rust error categories."""

from __future__ import annotations


class WorkerError(Exception):
    """Base error mapped into a structured `WorkerResponse` error payload."""

    def __init__(self, category: str, message: str) -> None:
        super().__init__(message)
        self.category = category
        self.message = message


class WorkerValidationError(WorkerError):
    """Invalid input schema, missing required argument, or type mismatch."""

    def __init__(self, message: str) -> None:
        super().__init__("invalid_request", message)


class WorkerPermissionError(WorkerError):
    """Attempted filesystem escape, disallowed extension, or blocked network call."""

    def __init__(self, message: str) -> None:
        super().__init__("permission_denied", message)


class WorkerSizeLimitError(WorkerError):
    """Input/output payload, file, or decompressed archive exceeds configured cap."""

    def __init__(self, message: str) -> None:
        super().__init__("size_limit_exceeded", message)


class WorkerCorruptInputError(WorkerError):
    """Corrupt, truncated, or unparseable input document or structure."""

    def __init__(self, message: str) -> None:
        super().__init__("corrupt_input", message)


class WorkerDependencyError(WorkerError):
    """Required optional Python dependency is missing from this environment."""

    def __init__(self, message: str) -> None:
        super().__init__("missing_dependency", message)


class WorkerCancelledError(WorkerError):
    """Co-operative cancellation observed while running an operation."""

    def __init__(self, message: str = "Operation cancelled") -> None:
        super().__init__("cancelled", message)
