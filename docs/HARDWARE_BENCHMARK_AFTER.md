# SON V6 — Hardware & Performance Benchmarks (AFTER Optimization)

**Test Environment:** Windows 11 x64 (`26300`), Balanced Power Plan, AC Plugged (`100%`), Ryzen 7 7840HS (`8C/16T`), RTX 4060 Laptop GPU (`8188 MiB`, Driver `621.47`), `16 GB` RAM, Ollama `0.40.22` (`OLLAMA_HOST=localhost:11434`, `OLLAMA_MAX_LOADED_MODELS=1`).

---

## 1. RTX 4060 GPU & 5-Model Ollama Verification (`keep_alive` + Clean Unload Transitions)

Verified end-to-end across all 5 configured models with `keep_alive: "15m"` for active chat/planning/vision models, `keep_alive: "60s"` for embeddings, and explicit `keep_alive: 0` unloads between heavy model switches:

| Model | Context | Load Duration (ms) | Warm Gen Speed (tok/s) | Processor | VRAM Used / Free | GPU Util / Temp / Power |
|---|---|---|---|---|---|---|
| `qwen3.5:4b` | `4096` | `5.7` | **`63.48`** | `100% GPU` | `4,578 MiB` / `3,379 MiB` | `7%` post / `68.25°C` / `64.62 W` |
| `mimo-v2.6:latest` | `4096` | `7.3` | **`41.51`** (`bench`: `99.52 ms` chat, `68.89 ms` TTFT stream) | `100% GPU` | `7,165 MiB` / `792 MiB` | `8%` post / `67.56°C` / `51.50 W` |
| `Qwen3:8b` | `4096` | `4.7` | **`43.70`** | `100% GPU` | `6,338 MiB` / `1,619 MiB` | `99%` / `81.47°C` / `95.29 W` |
| `qwen3-vl:8b` | `2048` | `4.9` | **`44.86`** | `100% GPU` | `7,684 MiB` / `273 MiB` | `98%` / `80.35°C` / `92.40 W` |
| `nomic-embed-text:latest` | `2048` | warm | `17 ms` (2 inputs) / `110.59 ms` (batch 16 misses) / `0.0003 ms` cached | `100% GPU` | `768d` exact | — |

---

## 2. Rust Backend Release Benchmarks (`bench_v4_3_suite.exe`) — BEFORE vs AFTER

| Benchmark | Scale / Notes | BEFORE Median | AFTER Median | AFTER P95 | Speedup |
|---|---|---|---|---|---|
| `sqlite_filtered_get_facts_50` | `1,000` rows | `0.181 ms` | **`0.053 ms`** | `0.062 ms` | **`3.42×`** |
| `sqlite_filtered_get_facts_50` | `10,000` rows | `1.749 ms` | **`0.051 ms`** | `0.055 ms` | **`34.29×`** |
| `sqlite_filtered_get_facts_50` | `100,000` rows | `18.543 ms` | **`0.057 ms`** | `0.062 ms` | **`325.32×`** (`52.6 -> 17,583 ops/s`) |
| `vector_topk_scan_1k_768d` | `1k × 768d` | `0.564 ms` | **`0.087 ms`** | `0.204 ms` | **`6.48×`** (`1,806 -> 9,257 ops/s`) |
| `vector_topk_scan_10k_768d` | `10k × 768d` | `6.522 ms` | **`0.856 ms`** | `1.324 ms` | **`7.62×`** (`148.9 -> 1,107.8 ops/s`) |
| `vector_concurrent_4_readers` | `40 × 10k` scans | `105.93 ms` total | **`17.81 ms`** total | — | **`5.95×`** (`377.6 -> 2,246.5 scans/s`) |
| `vector_topk_scan_100k_768d` | `100k × 768d` (`mmap=512MB`) | `160.388 ms` | **`65.967 ms`** | `66.444 ms` | **`2.43×`** (`6.1 -> 15.3 ops/s`) |
| `vector_correctness_vs_f64_reference` | top-5 | EXACT MATCH | **EXACT MATCH** (`max delta < 1e-5`) | — | Preserved |
| `ollama_unavailable_health_probe` | `127.0.0.1:9` offline | `612.46 ms` | **`253.51 ms`** | — | **`2.42×`** |
| `ipc_named_pipe_hardware_telemetry` | `n=50` | `0.266 ms` (`mean 12.567 ms`) | **`0.153 ms`** (`mean 5.683 ms`) | `0.450 ms` | **`1.74×` median / `2.21×` mean** |
| `ipc_named_pipe_ping_rtt` | `n=200` | `0.023 ms` | **`0.017 ms`** | `0.034 ms` | **`1.35×`** (`40.6k -> 50.6k ops/s`) |
| `system_monitor_cpu_and_memory_light` | `n=100` | `0.070 ms` | **`0.050 ms`** | `0.140 ms` | **`1.40×`** |
| `screen_capture_primary_jpeg` | `n=5` | `42.293 ms` | **`35.392 ms`** | `45.532 ms` | **`1.19×`** |
| `uia_shared_repeated_lookup` | `n=20` | `27.497 ms` | **`26.240 ms`** | `35.196 ms` | **`1.05×`** |

---

## 3. Python `ai_ml_worker` (`3.14.3` + `numpy 2.5.5` CPU) — BEFORE vs AFTER

| Operation | BEFORE Median / P95 | AFTER Median / P95 | Speedup |
|---|---|---|---|
| `rerank_documents` (`400` docs, top-`10`) | `19.52 ms` / `22.40 ms` | **`9.85 ms` / `10.06 ms`** | **`1.98×` median / `2.23×` p95** |
| `score_embeddings` (`1,500 × 768d`) | `35.99 ms` / `270.61 ms` | **`23.71 ms` / `26.02 ms`** | **`1.52×` median / `10.40×` p95** |
| `profile_tabular_dataset` (`5,000` CSV rows) | `21.44 ms` / `28.68 ms` | **`17.22 ms` / `20.76 ms`** | **`1.25×` median / `1.38×` p95** |
