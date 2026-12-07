"""Entrypoint for SON's isolated `document_worker` process."""

from __future__ import annotations

import json
import sys
from pathlib import Path

# Insert `<python/workers>` cleanly so worker runs identically under Python `-I` isolated mode.
_WORKERS_ROOT = Path(__file__).resolve().parents[1]
if str(_WORKERS_ROOT) not in sys.path:
    sys.path.insert(0, str(_WORKERS_ROOT))

from common.protocol import WorkerHost  # noqa: E402
from document_worker.operations.extract import (  # noqa: E402
    op_extract_docx,
    op_extract_metadata,
    op_extract_pdf,
    op_extract_structured_summary,
    op_extract_tables,
    op_extract_text,
)


def build_host() -> WorkerHost:
    manifest = json.loads(
        (Path(__file__).resolve().parent / "worker_manifest.json").read_text(encoding="utf-8")
    )
    host = WorkerHost(
        worker_id=str(manifest["worker_id"]),
        version=str(manifest["version"]),
        required_packages=list(manifest.get("required_packages") or []),
    )
    host.register("extract_text", op_extract_text)
    host.register("extract_metadata", op_extract_metadata)
    host.register("extract_tables", op_extract_tables)
    host.register("extract_pdf", op_extract_pdf)
    host.register("extract_docx", op_extract_docx)
    host.register("extract_structured_summary", op_extract_structured_summary)
    return host


if __name__ == "__main__":
    sys.exit(build_host().run_stdio_forever())
