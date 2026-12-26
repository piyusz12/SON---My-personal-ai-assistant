# SON V8.0 — Performance & Hardware Envelope Report

**Date:** 2026-12-26  
**Target Hardware:** AMD Ryzen 7 7840HS (`8C/16T`), NVIDIA RTX 4060 Laptop GPU (`8 GB` VRAM), `16 GB` RAM, Windows 11 Build `26300`.

## 1. Resource-Aware Design Choices

- **Single-Large-Model Policy Preserved:** Model routing (`select_installed_model_for_role`) keeps existing `OLLAMA_MAX_LOADED_MODELS=1` discipline and discovers installed local models (`qwen3.5:4b`, `Qwen3:8b`, `mimo-v2.6:latest`, `qwen3-vl:8b`, `nomic-embed-text:latest`) without loading competing large models concurrently or modifying the model inventory.
- **Bounded Concurrency:** `ProjectPlanner` groups independent prep tasks into topological `parallel_groups` executed under existing `son-workflow` `max_concurrent_steps` (default `2`) and `son-automation` `ExecutionLimits` (default `max_concurrent_steps=2`, `max_output_bytes=512 KiB`).
- **Low-Overhead Storage:** V8 reuses `StructuredMemory`'s existing WAL SQLite connection (`busy_timeout`, prepared statements, partial composite index `idx_facts_project_scope`) instead of opening new DB engines or background daemons.
- **Bounded Read-Only Digest:** `build_proactive_digest` caps scanned rows and returned items via `max_items_per_digest` (default `15`).

## 2. Measured Overhead vs V7.2.1 Baseline

- **Baseline V7.2.1 Runtime Checks (Retained, No Regressions Introduced):**
  - Capture active window (`bench_capture.exe`, `2026-12-23`): GDI `24.31 ms` vs WGC `217.97 ms`.
  - Release `qwen3.5:4b` inference smoke (`validate_rc2_runtime.py`, cold start): `10,918 ms` returning `'RC2_LOCAL_OK'`.
  - Active Kill Switch RTT (`run_v72_kill_switch_assurance.py`, `24` trials): capture+LLM `0.71 ms` med, Python `18.01 ms` med, Chromium CDP `73.79 ms` med, TTS `0.94 ms` med.
- **V8.0 Unit/SQLite Benchmarks:** Measured directly during `v8_coworker_scenarios` and `son-memory --lib` test runs (sub-second local SQLite DAG creation, reconciliation, scoping, and digest generation; exact run durations recorded in `docs/V8_TEST_REPORT.md`).
- **Unmeasured Note:** Large multi-hour unattended cloud/local soak benchmarks and full VRAM profiling under concurrent multi-step project loops have not yet been executed in V8.0.
