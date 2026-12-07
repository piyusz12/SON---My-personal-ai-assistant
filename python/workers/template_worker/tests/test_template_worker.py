"""Tests for `template_worker` SDK starter."""

from __future__ import annotations

import sys
from pathlib import Path

_WORKERS_ROOT = Path(__file__).resolve().parents[2]
if str(_WORKERS_ROOT) not in sys.path:
    sys.path.insert(0, str(_WORKERS_ROOT))

from common.protocol import PROTOCOL_VERSION  # noqa: E402
from template_worker.worker import build_host  # noqa: E402


def test_template_worker_ping_echo() -> None:
    host = build_host()
    res = host.handle_request_dict(
        {
            "protocol_version": PROTOCOL_VERSION,
            "request_id": "req_tpl",
            "worker_id": "template_worker",
            "operation": "ping_echo",
            "correlation_id": "c1",
            "deadline_ms": 5000,
            "arguments": {"message": "hello polyglot"},
            "resource_budget": {"max_output_bytes": 65536},
            "capability_permissions": {"allow_network": False},
        }
    )
    assert res["status"] == "ok"
    assert res["result"]["echo"] == "hello polyglot"
