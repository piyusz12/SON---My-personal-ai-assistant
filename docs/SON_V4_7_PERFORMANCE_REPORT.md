# SON V4.7 — Polyglot Performance & Hardware Resource Report

**Target Machine:** Windows 11 x64 | AMD Ryzen 7 7840HS | NVIDIA RTX 4060 Laptop GPU (8 GB VRAM) | 16 GB RAM  
**Benchmark Command:** `cargo run --release -p son-ipc --example bench_v4_7_polyglot` (`CPython 3.14.3` via `python\.venv`)

## Measured Results

| Benchmark Metric | Observed Result |
|---|---:|
| `document_worker` cold startup (`spawn` + `WinJobObject` + `__handshake__`) | **189.26 ms** |
| `ai_ml_worker` cold startup (`spawn` + `WinJobObject` + `__handshake__`) | **166.80 ms** |
| Warm worker active check (`start_worker` deduplication) | **0.01 ms** |
| Small document extraction (`extract_text`, 10-run average) | **1.99 ms** |
| Large document extraction (`extract_text`, ~480 KB truncated at limit) | **2.91 ms** |
| AI/ML hybrid BM25 + MMR reranking (`50` candidate docs, `top_k=5`) | **2.15 ms** |
| `document_worker` idle & peak RSS memory (`K32GetProcessMemoryInfo`) | **24.14 MB** |
| `ai_ml_worker` peak RSS memory (`K32GetProcessMemoryInfo`) | **21.36 MB** |
| Graceful shutdown of all active workers | **28.55 ms** |
| Full worker stop + recovery restart cycle | **196.78 ms** |

## Resource Optimization Notes
- **Zero boot overhead:** `SonOrchestrator::new` discovers manifests and Python path readiness only; zero Python processes run at SON startup.
- **Zero VRAM duplication:** Both reference workers use `0 MB` GPU VRAM (`vram_budget_mb = 0`), leaving the full RTX 4060 8 GB budget free for Ollama inference (`ModelResourceManager`).
- **Idle reaping:** Active workers exceeding `idle_shutdown_secs` (`120s`) are torn down automatically on the 30s `idle-maintenance` loop.
- **When Rust stays preferred:** Single-call OS telemetry, UIA, OCR (`WinRT`), SQLite queries, and vector search stay directly in native Rust with zero IPC spawn latency.
