# SON V4.4 — Benchmark Results (Pre-V4.4 vs Post-V4.4)

**Measurement Date:** December 2, 2026  
**Target Hardware:** Windows 11 x64 | AMD Ryzen 7 7840HS | NVIDIA GeForce RTX 4060 Laptop GPU (8 GB VRAM) | 16 GB RAM  
**Pre-V4.4 Run:** `bench_v4_3_suite.exe` (PID `28360`, Release) — recorded in [V4_4_RUNTIME_PERFORMANCE_BASELINE.md](file:///C:/AI/SON/docs/V4_4_RUNTIME_PERFORMANCE_BASELINE.md)  
**Post-V4.4 Run:** `bench_v4_3_suite.exe` (PID `56796`, Release, built in isolated `--target-dir %TEMP%\son-v44-target` to preserve live running `son-backend.exe` PID `62716`)  
**.NET Desktop Release Run:** `dotnet test SON.Desktop.Tests.csproj -c Release -p:BaseOutputPath=%TEMP%/son-v44-dotnet/` (`25/25` passing in `6.2068 s`)

---

## 1. Key V4.4 Before / After Summary

| Metric | Pre-V4.4 | Post-V4.4 | Observed Change |
|---|---:|---:|---|
| Idle 5s Automation Loop DB/Tick Churn (`idle_5s_automation_loop`) | Fixed `500 ms` polling (~`10` `tick_once` loops + ~`40` SQLite queries in `5s`) | **`ticks=0`** (`5s` window with `0` active routines, event-driven `Notify` sleep up to governor interval) | **Idle polling ticks eliminated (`0` ticks / `5s`)** |
| Configuration Load (`startup_breakdown cfg`) | `1.95 ms` | **`1.54 ms`** | `-0.41 ms` |
| Warm Orchestrator Bootstrap (`warm_bootstrap`) | `85.34 ms` | **`57.85 ms`** | **1.48x faster** (`-32.2%`) |
| Cold Orchestrator Bootstrap (`cold_bootstrap`) | `30.10 ms` | `40.97 ms` | Initializes governor, model manager & adaptive wiring (`+10.87 ms`) |
| Named Pipe `ping` RTT (`ipc_named_pipe_ping_rtt`) | `0.024 ms` (`41,168.4 req/s`) | **`0.017 ms` (`54,064.3 req/s`)** | **1.31x throughput** |
| Vector Top-5 Scan `100k x 768-d` (`vector_topk_scan_100k_768d`) | `201.243 ms` median | **`157.302 ms` median** (`p95=160.303 ms`, `6.4 ops/s`) | **1.28x faster** (`-21.8%`) |
| Workflow 3-step DAG (`workflow_3step_create_plan_exec_events`) | `5.361 ms` median (`10.2 ops/s`) | **`4.056 ms` median** (`10.4 ops/s`) | **1.32x faster median** |
| Tool Schema Cache (`tool_registry_to_ollama_tools_cached`) | `1,430,001.4 ops/s` | **`2,049,600.3 ops/s`** | **1.43x throughput** |
| `SystemMonitor` Light / Full Snapshot | `0.130 ms` / `0.387 ms` | **`0.053 ms` / `0.279 ms`** | **2.45x / 1.39x faster** |
| `UiaClient::shared` Repeated Lookup | `0.239 ms` (`4,132.7 ops/s`) | **`0.161 ms` (`5,016.8 ops/s`)** | **1.48x faster** |
| Sustained 150-op Mixed Workload (`sustained_mixed_150_ops`) | `640.10 ms` (`wal=1,643,944` B) | **`634.57 ms`** (`RSS 66.55 -> 66.69 MB`, `+0.14 MB`, `wal=1,643,944` B) | Stable low WAL & RSS growth |

---

## 2. Complete Post-V4.4 Subsystem Measurements (PID `56796`, Release)

### 2.1 SQLite Structured & Vector Memory
- **Structured `100k` rows (`cache_size=10000`, `mmap_size=67108864`, `WAL`, `NORMAL`):**
  - `sqlite_single_insert`: median `0.029 ms`, `p95=0.111 ms`, `19,476.5 ops/s`
  - `sqlite_pref_lookup`: median `0.002 ms`, `p95=0.003 ms`, `417,362.3 ops/s`
  - `sqlite_filtered_get_facts_50`: median `0.029 ms`, `p95=0.036 ms`, `32,393.9 ops/s`
  - `sqlite_concurrent_8_threads` (`400` ops on `10k`): `15.77 ms` total (**`25,369.0 ops/s`**)
  - `sqlite_reopen_recovery` (`100k`): `7.029 ms`
- **Vector `768-d` (`cache_size=16384`, `mmap_size=268435456`):**
  - Correctness vs `f64` reference: `EXACT MATCH (max delta < 1e-5)`
  - `vector_single_upsert_768d`: median `0.033 ms` (`26,169.8 ops/s`)
  - `vector_topk_scan_1k_768d`: median `0.444 ms` (`2,152.5 ops/s`)
  - `vector_topk_scan_10k_768d`: median `5.995 ms` (`165.7 ops/s`)
  - `vector_concurrent_4_readers` (`40` scans on `10k`): `77.90 ms` total (`513.5 scans/s`)
  - `vector_topk_scan_100k_768d`: median `157.302 ms`, `p95=160.303 ms`, `RSS=27.34 MB`

### 2.2 Ollama Inference & Embeddings
- Installed local models (`9`): `qwen3-vl:8b`, `llama3.2:latest`, `llama3.2-vision:latest`, `qwen2.5-coder:7b`, `deepseek-r1:8b`, `sendmeaiohyeah/whisper-large-v2:latest`, `nomic-embed-text:latest`, `Qwen3:8b`, `llama3.1:latest`
- `ollama_unavailable_health_probe`: `614.42 ms` (`healthy=false`)
- `ollama_embed_cold` (`nomic-embed-text:latest`): `1,655.56 ms`
- `ollama_embed_cached_hit` (`1000` iters): mean `0.0002 ms` (`4,278,990 ops/s`)
- `ollama_embed_batch_16_misses` (`768-d`): `113.01 ms`
- `ollama_chat_first` / `warm` (`llama3.2:latest`): `4,017.24 ms` → **`46.63 ms`**
- `ollama_chat_stream` (`llama3.2:latest`): TTFT **`22.79 ms`**, total `49.16 ms` (`3` chunks)

### 2.3 IPC & .NET Desktop Serialization / UI
- Named Pipe connect: `0.092 ms`; `1KB`/`16KB`/`256KB`/`2MB` RTT: `0.035 ms` / `0.052 ms` / `0.829 ms` / `6.645 ms`
- HTTP `/ipc` `ping` RTT: `0.077 ms` (`12,198.1 ops/s`); WebSocket `/ws` `ping` RTT: `0.039 ms` (`22,097.5 ops/s`)
- `.NET` `Benchmark_Json_DirectSpan_Vs_DoubleParse_And_ViewModel` (`Release`, `xUnit`):
  - `1.6 KB`: `13.1 KB/op` legacy → **`7.1 KB/op`** direct (`0.061 ms`)
  - `17.2 KB`: `145.9 KB/op` legacy → **`76.6 KB/op`** direct (`0.722 ms`)
  - `170.9 KB`: `1,448.1 KB/op` legacy → **`754.4 KB/op`** direct (`4.798 ms`)
  - Navigation `1000` switches: `7.76 ms` (`0.0078 ms/op`); `1000`-item filter: `0.134 ms/op`

### 2.4 Skipped Platform Case (Session Isolation Disclosure)
- `screen_capture_primary_jpeg` reported `SKIPPED (GDI capture failure: BitBlt failed in session 15 (InteractiveDesktopAvailable): The handle is invalid. (0x80070006))` because the terminal benchmark runner executes outside an unlocked interactive GDI desktop handle.
