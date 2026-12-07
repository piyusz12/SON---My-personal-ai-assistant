"""Secret-scrubbing stderr logger for isolated SON Python workers.

Critically, all logs emit strictly to `sys.stderr` so binary length-prefixed
protocol frames on `stdout` can never be corrupted by logging noise.
"""

from __future__ import annotations

import json
import logging
import re
import sys
from typing import Any

_SECRET_PATTERNS = [
    re.compile(r"(SON_IPC_TOKEN|SON_APPROVAL_SECRET|E2B_API_KEY)\s*[:=]\s*\S+", re.IGNORECASE),
    re.compile(r"(Bearer|token|secret|password|api_key)\s*[:=]\s*['\"]?[^\s'\"]+", re.IGNORECASE),
    re.compile(r"sk-[A-Za-z0-9_-]{12,}"),
]


def scrub_sensitive_text(raw: str) -> str:
    """Redacts known credential patterns before emitting diagnostics to stderr."""
    clean = raw
    for pat in _SECRET_PATTERNS:
        clean = pat.sub("[REDACTED]", clean)
    return clean


class _StderrJsonFormatter(logging.Formatter):
    def format(self, record: logging.LogRecord) -> str:
        payload: dict[str, Any] = {
            "level": record.levelname,
            "worker": record.name,
            "message": scrub_sensitive_text(record.getMessage()),
        }
        return json.dumps(payload, ensure_ascii=False)


def get_worker_logger(worker_id: str) -> logging.Logger:
    """Returns a singleton JSON logger bound strictly to `sys.stderr`."""
    logger = logging.getLogger(f"son.worker.{worker_id}")
    if not logger.handlers:
        handler = logging.StreamHandler(sys.stderr)
        handler.setFormatter(_StderrJsonFormatter())
        logger.addHandler(handler)
        logger.setLevel(logging.INFO)
        logger.propagate = False
    return logger
