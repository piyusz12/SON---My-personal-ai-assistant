"""Entrypoint for SON's isolated `ai_ml_worker` process."""

from __future__ import annotations

import json
import sys
from pathlib import Path

_WORKERS_ROOT = Path(__file__).resolve().parents[1]
if str(_WORKERS_ROOT) not in sys.path:
    sys.path.insert(0, str(_WORKERS_ROOT))

from ai_ml_worker.operations.ml_ops import (  # noqa: E402
    op_evaluate_retrieval_metrics,
    op_extract_structured_fields,
    op_profile_tabular_dataset,
    op_rerank_documents,
    op_score_embeddings,
)
from common.protocol import WorkerHost  # noqa: E402


def build_host() -> WorkerHost:
    manifest = json.loads(
        (Path(__file__).resolve().parent / "worker_manifest.json").read_text(encoding="utf-8")
    )
    host = WorkerHost(
        worker_id=str(manifest["worker_id"]),
        version=str(manifest["version"]),
        required_packages=list(manifest.get("required_packages") or []),
    )
    host.register("rerank_documents", op_rerank_documents)
    host.register("score_embeddings", op_score_embeddings)
    host.register("profile_tabular_dataset", op_profile_tabular_dataset)
    host.register("extract_structured_fields", op_extract_structured_fields)
    host.register("evaluate_retrieval_metrics", op_evaluate_retrieval_metrics)
    return host


if __name__ == "__main__":
    sys.exit(build_host().run_stdio_forever())
