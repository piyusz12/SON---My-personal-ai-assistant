"""Unit and boundary tests for `ai_ml_worker`."""

from __future__ import annotations

import socket
import sys
from pathlib import Path

_WORKERS_ROOT = Path(__file__).resolve().parents[2]
if str(_WORKERS_ROOT) not in sys.path:
    sys.path.insert(0, str(_WORKERS_ROOT))

from ai_ml_worker.worker import build_host  # noqa: E402
from common.errors import WorkerPermissionError  # noqa: E402
from common.protocol import PROTOCOL_VERSION  # noqa: E402


def _req(op: str, args: dict, roots: list[str] | None = None, *, deadline_ms: int = 10000) -> dict:
    return {
        "protocol_version": PROTOCOL_VERSION,
        "request_id": "req_ml_1",
        "worker_id": "ai_ml_worker",
        "operation": op,
        "correlation_id": "corr_ml",
        "deadline_ms": deadline_ms,
        "arguments": args,
        "resource_budget": {
            "max_output_bytes": 1048576,
            "memory_budget_mb": 768,
            "max_duration_ms": deadline_ms,
            "vram_budget_mb": 0,
        },
        "capability_permissions": {
            "allowed_roots": roots or [],
            "allowed_write_roots": [],
            "allowed_file_formats": [".csv", ".json", ".txt", ".md"],
            "allow_network": False,
            "allow_subprocess": False,
            "required_models": [],
        },
    }


def test_rerank_embeddings_eval_and_profiling(tmp_path: Path) -> None:
    host = build_host()

    rerank = host.handle_request_dict(
        _req(
            "rerank_documents",
            {
                "query": "rust workflow durability",
                "documents": [
                    {"id": "d1", "text": "Gardening tips and flowers"},
                    {
                        "id": "d2",
                        "text": "Rust workflow engine provides SQLite durability checkpoints",
                    },
                    {"id": "d3", "text": "Windows GPU VRAM monitoring notes"},
                ],
                "top_k": 2,
            },
        )
    )
    assert rerank["status"] == "ok"
    assert rerank["result"]["ranked"][0]["id"] == "d2"

    emb = host.handle_request_dict(
        _req(
            "score_embeddings",
            {
                "query_vector": [1.0, 0.0, 0.0],
                "candidate_vectors": [[0.0, 1.0, 0.0], [0.9, 0.1, 0.0]],
                "top_k": 2,
            },
        )
    )
    assert emb["status"] == "ok"
    assert emb["result"]["scores"][0]["index"] == 1

    csv_file = tmp_path / "bench.csv"
    csv_file.write_text("name,score\na,10\nb,20\nc,\n", encoding="utf-8")
    prof = host.handle_request_dict(
        _req("profile_tabular_dataset", {"path": str(csv_file)}, [str(tmp_path)])
    )
    assert prof["status"] == "ok"
    assert prof["result"]["row_count"] == 3
    assert prof["result"]["columns"]["score"]["mean"] == 15.0

    eval_res = host.handle_request_dict(
        _req(
            "evaluate_retrieval_metrics",
            {
                "cases": [{"relevant_ids": ["d2"], "retrieved_ids": ["d2", "d1"]}],
                "k": 2,
            },
        )
    )
    assert eval_res["status"] == "ok"
    assert eval_res["result"]["mrr"] == 1.0


def test_network_block_protocol_mismatch_and_invalid_inputs() -> None:
    host = build_host()

    bad_proto = _req("rerank_documents", {"query": "x", "documents": ["a"]})
    bad_proto["protocol_version"] = "9.9"
    res = host.handle_request_dict(bad_proto)
    assert res["status"] == "error"
    assert res["error_category"] == "protocol_mismatch"

    unknown_op = host.handle_request_dict(_req("arbitrary_exec", {"code": "1+1"}))
    assert unknown_op["status"] == "error"
    assert unknown_op["error_category"] == "unknown_operation"

    # Trigger network guard verification
    _ = host.handle_request_dict(_req("__health__", {}))
    sock = socket.socket()
    try:
        try:
            sock.connect(("93.184.216.34", 80))
            raise AssertionError("Expected WorkerPermissionError for blocked external socket")
        except WorkerPermissionError:
            pass
    finally:
        sock.close()


def test_jsonschema_manifest_and_response_compliance() -> None:
    import json

    import jsonschema

    schemas_dir = _WORKERS_ROOT.parent / "schemas"
    manifest_schema = json.loads((schemas_dir / "worker_manifest.schema.json").read_text())
    resp_schema = json.loads((schemas_dir / "worker_response.schema.json").read_text())

    for wid in ("document_worker", "ai_ml_worker", "template_worker"):
        manifest = json.loads((_WORKERS_ROOT / wid / "worker_manifest.json").read_text())
        jsonschema.validate(instance=manifest, schema=manifest_schema)

    host = build_host()
    resp = host.handle_request_dict(
        _req(
            "extract_structured_fields",
            {"text": "Owner: Dad\nDate: 2026-12-07\nCount: 42"},
        )
    )
    jsonschema.validate(instance=resp, schema=resp_schema)
    assert resp["result"]["fields"]["owner"] == "Dad"
    assert isinstance(resp["metadata"].get("rss_mb"), float)


def test_ml_ops_rejects_nan_bool_and_handles_nested_json(tmp_path: Path) -> None:
    host = build_host()

    # Nested dict/list cells in JSON datasets must not crash distinct counting
    nested_json = tmp_path / "nested.json"
    nested_json.write_text(
        '[{"id": 1, "meta": {"a": 1}}, {"id": 2, "meta": {"a": 1}}, {"id": 3, "meta": [1, 2]}]',
        encoding="utf-8",
    )
    prof = host.handle_request_dict(
        _req("profile_tabular_dataset", {"path": str(nested_json)}, [str(tmp_path)])
    )
    assert prof["status"] == "ok"
    assert prof["result"]["columns"]["meta"]["distinct_count"] == 2

    # Non-finite vectors, booleans, and invalid top_k/lambda must fail cleanly as validation errors
    for bad_op, bad_args in [
        (
            "score_embeddings",
            {"query_vector": [float("nan"), 1.0], "candidate_vectors": [[1.0, 0.0]]},
        ),
        (
            "score_embeddings",
            {"query_vector": [True, 1.0], "candidate_vectors": [[1.0, 0.0]]},
        ),
        (
            "score_embeddings",
            {"query_vector": [1.0, 0.0], "candidate_vectors": [["x", 0.0]]},
        ),
        (
            "rerank_documents",
            {"query": "rust", "documents": ["rust"], "diversity_lambda": float("nan")},
        ),
        (
            "rerank_documents",
            {"query": "rust", "documents": ["rust"], "top_k": True},
        ),
        (
            "evaluate_retrieval_metrics",
            {"cases": [{"relevant_ids": ["a"], "retrieved_ids": ["a"]}], "k": "bad"},
        ),
        (
            "profile_tabular_dataset",
            {"path": str(nested_json), "max_rows": True},
        ),
        (
            "profile_tabular_dataset",
            {"path": str(nested_json), "max_rows": "abc"},
        ),
        (
            "extract_structured_fields",
            {"text": "Email: a@b.com", "fields": "email"},
        ),
    ]:
        out = host.handle_request_dict(_req(bad_op, bad_args, [str(tmp_path)]))
        assert out["status"] == "error", f"Expected error for {bad_op} {bad_args}"
        assert out["error_category"] == "invalid_request", f"Got {out}"
