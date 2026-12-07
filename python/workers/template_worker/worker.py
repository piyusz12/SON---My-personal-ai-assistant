"""Standard SON V4.7 starter template demonstrating the Python Worker SDK (`common.protocol`)."""

from __future__ import annotations

import json
import sys
from pathlib import Path
from typing import Any

_WORKERS_ROOT = Path(__file__).resolve().parents[1]
if str(_WORKERS_ROOT) not in sys.path:
    sys.path.insert(0, str(_WORKERS_ROOT))

from common.errors import WorkerValidationError  # noqa: E402
from common.protocol import WorkerHost, WorkerRequestContext  # noqa: E402


def op_ping_echo(ctx: WorkerRequestContext) -> dict[str, Any]:
    msg = str(ctx.arguments.get("message") or "").strip()
    if not msg:
        raise WorkerValidationError("'message' must not be empty.")
    ctx.check_deadline()
    return {
        "echo": msg,
        "worker_id": ctx.worker_id,
        "correlation_id": ctx.correlation_id,
    }


def build_host() -> WorkerHost:
    manifest = json.loads(
        (Path(__file__).resolve().parent / "worker_manifest.json").read_text(encoding="utf-8")
    )
    host = WorkerHost(
        worker_id=str(manifest["worker_id"]),
        version=str(manifest["version"]),
        required_packages=list(manifest.get("required_packages") or []),
    )
    host.register("ping_echo", op_ping_echo)
    return host


if __name__ == "__main__":
    sys.exit(build_host().run_stdio_forever())
