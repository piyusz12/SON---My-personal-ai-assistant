# Python Worker Runtime QA Test Results (Phase 6)

- **Environment:** CPython `3.14.3` managed via `uv` (`C:\AI\SON\python\.venv\Scripts\python.exe`), `ruff`, `pytest 9.2.0`, supervised by Rust `son-python-runtime` (`WinJobObject` + sanitized environment + 4-byte BE framed stdio JSON protocol v1.0).
- **Status:** **PASS**

## 1. Standalone Python Quality & Worker Suite (`C:\AI\SON\python`)

| Check | Result | Notes |
|---|---|---|
| `uv run ruff check .` | **PASS** | `All checks passed!` (`E`, `F`, `I`, `UP`, `B`, `S`) |
| `uv run ruff format --check .` | **PASS** | `17 files already formatted` |
| `uv run pytest -v` | **PASS (8/8)** | All tests passed in `1.94s` |

Covered workers and safety checks:
- `workers/document_worker/tests/test_document_worker.py`: protocol handshake, real DOCX & PDF extraction, corrupt DOCX & ZIP-bomb / archive-expansion handling, missing/oversized file rejection, framed stdio roundtrip over live subprocess, cooperative cancellation.
- `workers/ai_ml_worker/tests/test_ai_ml_worker.py`: local reranking/embeddings/evaluation, blocked outbound network enforcement, protocol mismatch rejection, JSON Schema (`worker_manifest.schema.json`, `worker_response.schema.json`) compliance.
- `workers/template_worker/tests/test_template_worker.py`: protocol ping/echo compliance.

## 2. Rust-Supervised Live Subprocess Integration (`crates/son-python-runtime` & `polyglot_v4_7_scenarios`)

Executed via `cargo test --workspace` (`son-python-runtime::runtime_scenarios` and `son-ipc::polyglot_v4_7_scenarios`):
- **Discovery & Missing/Invalid Runtime:** Validates SON-managed `.venv`; rejects nonexistent executables (`RuntimeUnavailable`).
- **Manifest Hardening:** Rejects `allow_arbitrary_code: true` manifests (`ManifestInvalid`), rejects unknown operations (`UnknownOperation`), missing args (`InvalidRequest`), and `5 MiB` oversized payloads (`MessageTooLarge`).
- **Credential & Environment Isolation:** Parent `SON_IPC_TOKEN` and `E2B_API_KEY` env vars are stripped and verified invisible inside Python `os.environ`.
- **Network & Path Isolation:** Unauthorized filesystem paths (`C:\Windows\System32\drivers\etc\hosts`) fail closed with `PermissionDenied`; unauthorized TCP socket connect (`93.184.216.34:80`) with `allow_network: false` fails closed as `OperationFailed` ("blocked").
- **Crash Recovery & Timeouts:** Worker crash on idempotent `crash_once` auto-restarts once (`restart_count == 1`) cleanly; infinite `sleep_forever` is terminated cleanly at configured timeout (`Timeout` error + child Job Object cleanup).
