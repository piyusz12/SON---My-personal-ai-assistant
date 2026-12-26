# SON V6 — Hardware & Performance Baseline Benchmarks (BEFORE Optimization)

**Test Environment:** Windows 11 x64 (`26300`), Balanced Power Plan, AC Plugged (`100%`), Ryzen 7 7840HS (`8C/16T`, `3.8 GHz`), RTX 4060 Laptop GPU (`8188 MiB`, Driver `621.47`), `16 GB` RAM (`5.91 GiB` free), Ollama `0.40.22` (`OLLAMA_MAX_LOADED_MODELS=1`).

---

## 1. RTX 4060 GPU & 5-Model Ollama Inference Baseline

Idle GPU before runs: `41.0°C`, `24%` GPU util, `12%` mem util, `7.40 W`, `959 MiB` VRAM used / `6998 MiB` free.

| Model | Context | Cold Load + Infer Wall (ms) | Load Duration (ms) | Warm Wall Median (ms) | Warm Prompt Speed (tok/s) | Warm Gen Speed (tok/s) | GPU Util / Processor | VRAM Used / Free | Power / Temp |
|---|---|---|---|---|---|---|---|---|---|
| `qwen3.5:4b` | `4096` | `6,827` | `5,059.7` | `1,525` (`1,481 / 1,570`) | `664–759` | **`69.51`** | `93–94%` / `100% GPU` | `4,658–4,694 MiB` / `3,263–3,299 MiB` | `82.1 W` / `62.7°C` |
| `mimo-v2.6:latest` | `4096` | `10,666` | `7,401.2` | `3,040` (`3,037 / 3,043`) | `444–650` | **`43.35`** | `98–99%` / `100% GPU` | **`7,245 MiB`** / `712 MiB` | `90.3 W` / `67.5°C` |
| `Qwen3:8b` | `4096` | `9,169` | `5,986.1` | `2,855` (`2,854 / 2,856`) | `1,478–1,481` | **`45.42`** | `100%` / `100% GPU` | `6,344 MiB` / `1,613 MiB` | `90.0 W` / `68.6°C` |
| `qwen3-vl:8b` (640×480 PNG) | `2048` | `13,872` | `7,399.7` | `4,263` | — | **`30.50`** | `98%` / `100% GPU` | **`7,774 MiB` / `183 MiB`** | `70.3 W` / `65.2°C` |
| `nomic-embed-text:latest` (batch 16) | `2048` | `2,328` | `2,174.9` | `91.5` (`90 / 93`) | — | ~`174` texts/s | `23–28%` / `100% GPU` | `1,261 MiB` used (`336 MB` model) | `30.7 W` / `53.0°C` |

---

## 2. Rust Backend Release Baseline (`bench_v4_3_suite.exe`)

| Benchmark | Scale / N | Median | P95 | Throughput / Notes |
|---|---|---|---|---|
| `sqlite_single_insert` | `1k–100k` | `0.043–0.049 ms` | `0.085–0.093 ms` | `~19.7k–20.5k ops/s` |
| `sqlite_pref_lookup` | `1k–100k` | `0.002–0.004 ms` | `0.002–0.006 ms` | `206k–430k ops/s` |
| `sqlite_filtered_get_facts_50` (`1k`) | `1,000` | `0.181 ms` | `0.231 ms` | `5,383 ops/s` |
| `sqlite_filtered_get_facts_50` (`10k`) | `10,000` | `1.749 ms` | `2.648 ms` | `538 ops/s` |
| `sqlite_filtered_get_facts_50` (`100k`) | `100,000` | **`18.543 ms`** | **`23.426 ms`** | **`52.6 ops/s` (Missing composite index bottleneck)** |
| `vector_topk_scan_1k_768d` | `1,000 × 768d` | `0.564 ms` | `0.680 ms` | `1,806.6 ops/s` |
| `vector_topk_scan_10k_768d` | `10,000 × 768d` | **`6.522 ms`** | `8.155 ms` | `148.9 ops/s` |
| `vector_topk_scan_100k_768d` | `100,000 × 768d` | **`160.388 ms`** | **`181.506 ms`** | **`6.1 ops/s` (Exceeds 256 MB mmap; single-thread BLOB decode)** |
| `vector_concurrent_4_readers` | `40 × 10k` | `105.93 ms` total | — | `377.6 scans/s` |
| `ollama_unavailable_health_probe` | offline | **`612.46 ms`** | — | **Slow connect/timeout latency** |
| `system_monitor_cpu_and_memory_light` | `n=100` | `0.070 ms` | `0.122 ms` | `12,715.9 ops/s` |
| `process_manager_is_app_running` | `n=20` | `6.025 ms` | `7.763 ms` | Full OS process table refresh per call |
| `screen_capture_primary_jpeg` | `n=5` | **`42.293 ms`** | `44.691 ms` | `24.5 FPS` ceiling (`BitBlt` + `GetDIBits` + JPEG) |
| `uia_shared_repeated_lookup` | `n=20` | `27.497 ms` | `29.153 ms` | `36.3 ops/s` |
| `ipc_named_pipe_ping_rtt` | `n=200` | `0.023 ms` | `0.036 ms` | `40,644.6 ops/s` |
| `ipc_named_pipe_hardware_telemetry` | `n=50` | `0.266 ms` | `0.435 ms` | **`mean=12.567 ms` due to cold/offline health probe spike** |

---

## 3. Application Startup, Process Memory, SSD & Python Baseline

- **`son-backend.exe --check-config`:** `29 ms` cold, `13 ms` warm.
- **`son-backend.exe --health`:** `783 ms` (`>600 ms` dominated by probes/startup).
- **Live Memory Footprint (Idle):**
  - `son-backend.exe` (PID `32740`): `14.0 MB` Working Set / `39.2 MB` Private
  - `SON.Desktop.exe` (PID `13920`): `43.0 MB` Working Set / `115.6 MB` Private
  - `ollama.exe` (PID `28420`): `22.8 MB` Working Set / `80.5 MB` Private
- **NVMe SSD (`C:\AI\SON`, 16 MiB block):** Write `2,549.9 MB/s`, OS-cached Read `2,831.7 MB/s`.
- **Python `ai_ml_worker` (`3.14.3` + `numpy 2.5.5` CPU):**
  - `rerank_documents` (400 docs, top-10): median **`19.52 ms`**, p95 `22.40 ms`
  - `score_embeddings` (1,500 × 768d, `numpy float64`): median **`35.99 ms`**, p95 **`270.61 ms`**
  - `profile_tabular_dataset` (5,000 CSV rows): median **`21.44 ms`**, p95 `28.68 ms`
