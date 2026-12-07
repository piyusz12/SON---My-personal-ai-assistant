# SON V4.7 — Python Worker SDK & Developer Guide

## 1. Layout & SDK Modules
- Shared SDK: [python/workers/common/](file:///C:/AI/SON/python/workers/common) (`protocol.py`, `manifest.py`, `errors.py`, `logging_utils.py`)
- Reference Workers:
  - [document_worker](file:///C:/AI/SON/python/workers/document_worker/worker.py) — bounded PDF/DOCX/CSV/JSON extraction, tables, metadata, SHA-256 hash, structured summary.
  - [ai_ml_worker](file:///C:/AI/SON/python/workers/ai_ml_worker/worker.py) — BM25+MMR hybrid reranking, cosine embedding scoring, tabular CSV/JSON profiling, structured field extraction, retrieval `@K` metrics.
  - [template_worker](file:///C:/AI/SON/python/workers/template_worker/worker.py) — minimal disabled-by-default SDK starter.

## 2. Scaffolding & Implementing a New Worker
1. Generate a compliant scaffold without modifying any Rust security code:
   ```powershell
   cd C:\AI\SON\python
   uv run python scripts/create_worker.py my_custom_worker --description "Custom analyzer" --operation analyze
   ```
2. Implement handler functions taking `WorkerRequestContext` and returning JSON-serializable `dict[str, Any]`:
   - Always call `ctx.check_deadline()` inside loops.
   - Always validate paths with `validate_path_in_roots(raw_path, ctx.allowed_roots)` and extensions with `validate_extension(path, ctx.allowed_file_formats)`.
   - Raise typed `WorkerError` subclasses (`WorkerValidationError`, `WorkerPermissionError`, `WorkerSizeLimitError`, `WorkerCorruptInputError`, `WorkerDependencyError`).
   - Use `self.logger` / `get_worker_logger(...)` for diagnostics; never print protocol corruption to raw stdout.
3. Validate schemas, Ruff lint/formatting, and tests:
   ```powershell
   .\scripts\validate_runtime.ps1
   ```
4. Once `son-backend.exe` restarts (or via IPC `python.refresh`), SON automatically discovers the validated manifest and exposes operations under `py.<worker_id>.<operation>` inside `DefensiveToolRegistry`.
