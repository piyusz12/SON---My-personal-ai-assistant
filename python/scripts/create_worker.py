"""CLI helper to scaffold a new manifest-governed SON V4.7 Python worker."""

from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

_ID_RE = re.compile(r"^[a-z0-9][a-z0-9_-]{1,47}$")


def scaffold_worker(worker_id: str, description: str, operation: str) -> Path:
    if not _ID_RE.match(worker_id):
        raise SystemExit(
            f"Invalid worker_id '{worker_id}'. Must match ^[a-z0-9][a-z0-9_-]{{1,47}}$."
        )
    if not _ID_RE.match(operation):
        raise SystemExit(
            f"Invalid operation '{operation}'. Must match ^[a-z0-9][a-z0-9_-]{{1,47}}$."
        )

    workers_root = Path(__file__).resolve().parents[1] / "workers"
    target = workers_root / worker_id
    if target.exists():
        raise SystemExit(f"Worker directory '{target}' already exists.")

    (target / "operations").mkdir(parents=True, exist_ok=False)
    (target / "tests").mkdir(parents=True, exist_ok=False)
    (target / "operations" / "__init__.py").write_text("", encoding="utf-8")

    manifest = {
        "schema_version": "1.0",
        "worker_id": worker_id,
        "version": "1.0.0",
        "display_name": worker_id.replace("_", " ").title(),
        "description": description,
        "entrypoint": "worker.py",
        "python_min_version": "3.12",
        "python_max_version": "3.15",
        "required_packages": [],
        "optional_dependency_group": None,
        "enabled_by_default": False,
        "permissions": {
            "allowed_roots": ["data"],
            "allowed_write_roots": [],
            "allow_network": False,
            "allow_subprocess": False,
            "allow_arbitrary_code": False,
            "required_models": [],
            "allowed_file_formats": [".txt", ".json"],
        },
        "limits": {
            "max_input_bytes": 1048576,
            "max_output_bytes": 1048576,
            "memory_budget_mb": 256,
            "cpu_percent_budget": 35,
            "vram_budget_mb": 0,
            "max_concurrency": 1,
            "default_timeout_ms": 15000,
            "idle_shutdown_secs": 120,
            "max_restarts": 2,
        },
        "operations": [
            {
                "name": operation,
                "description": f"Execute bounded {operation} task.",
                "risk_tier": "low",
                "idempotent": True,
                "required": ["input"],
                "parameters": {"input": {"type": "string", "description": "Input payload"}},
            }
        ],
    }
    (target / "worker_manifest.json").write_text(
        json.dumps(manifest, indent=2) + "\n", encoding="utf-8"
    )

    worker_py = f'''"""Isolated SON V4.7 worker `{worker_id}`."""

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


def op_{operation}(ctx: WorkerRequestContext) -> dict[str, Any]:
    val = str(ctx.arguments.get("input") or "").strip()
    if not val:
        raise WorkerValidationError("'input' must not be empty.")
    return {{"worker_id": ctx.worker_id, "operation": ctx.operation, "input": val}}


def build_host() -> WorkerHost:
    manifest = json.loads(
        (Path(__file__).resolve().parent / "worker_manifest.json").read_text(encoding="utf-8")
    )
    host = WorkerHost(str(manifest["worker_id"]), str(manifest["version"]))
    host.register("{operation}", op_{operation})
    return host


if __name__ == "__main__":
    sys.exit(build_host().run_stdio_forever())
'''
    (target / "worker.py").write_text(worker_py, encoding="utf-8")
    return target


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Scaffold a new SON V4.7 Python worker.")
    parser.add_argument("worker_id", help="Lowercase worker identifier")
    parser.add_argument("--description", default="Custom SON Python extension worker")
    parser.add_argument("--operation", default="run_task")
    args = parser.parse_args()
    created = scaffold_worker(args.worker_id, args.description, args.operation)
    print(f"Created worker scaffold at {created}")
