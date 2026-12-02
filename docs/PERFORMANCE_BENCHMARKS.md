# SON V4.3 — Reproducible Benchmark Suite & Optimization Analysis

**Benchmark Harness (Rust Release):** [`crates/son-ipc/examples/bench_v4_3_suite.rs`](file:///C:/AI/SON/crates/son-ipc/examples/bench_v4_3_suite.rs)  
**Benchmark Harness (.NET 8):** [`SON.Desktop.Tests/DesktopBenchmarks.cs`](file:///C:/AI/SON/SON.Desktop.Tests/DesktopBenchmarks.cs)

---

## 1. How to Reproduce

```powershell
# Rust deterministic subsystems A–F (Release profile, zero unstable unit test assertions)
cargo run --release -p son-ipc --example bench_v4_3_suite

# Existing subsystem benchmarks
cargo run --release -p son-workflow --example bench_workflow
cargo run --release -p son-ipc --example bench_computer_use
cargo run --release -p son-ipc --example bench_automation_v4_2

# .NET 8 JSON / Navigation / ViewModel allocation benchmark
dotnet test SON.Desktop.Tests\SON.Desktop.Tests.csproj -c Debug --filter "Category=Benchmark" --logger "console;verbosity=detailed" --nologo
```

---

## 2. Measured Before vs. After Optimization Impact (V4.3 Pass)

Comparing identical Release runs of `bench_v4_3_suite.exe` on `eb9f4ef` (pre-V4.3 baseline, PID `42144`) vs V4.3 final optimizations (PID `73976`):

| Benchmark | Pre-V4.3 Baseline (`eb9f4ef`) | V4.3 Optimized | Verified Delta | Engineering Root Cause |
|---|---:|---:|---:|---|
| **`vector_topk_scan_1k_768d`** | `0.865 ms` (`1,161.3 ops/s`) | **`0.470 ms`** (**`2,096.7 ops/s`**) | **1.84× faster** | Phase-1 `(rowid, blob)` scan skips reading text/metadata for non-winners; 4-way unrolled accumulators |
| **`vector_topk_scan_10k_768d`** | `9.122 ms` (`108.6 ops/s`) | **`6.927 ms`** (**`141.1 ops/s`**) | **1.32× faster** | Same two-phase scan + `256 MB` mmap window |
| **`vector_concurrent_4_readers` (40 scans @ 10k)** | `383.47 ms` (`104.3 scans/s`) | **`79.38 ms`** (**`503.9 scans/s`**) | **4.83× throughput** | `ReadConnLease` WAL read-only connection pool eliminates global read-mutex serialization |
| **`vector_topk_scan_100k_768d`** | `305.764 ms` (`3.3 ops/s`) | **`165.138 ms`** (**`5.9 ops/s`**) | **1.85× faster** | `256 MB` `mmap_size`, `16384`-page cache, two-phase `rowid` hydration only for top-5 |
| **`ollama_unavailable_health_probe`** | `2,033.04 ms` | **`607.78 ms`** | **3.35× faster** | `.connect_timeout(600 ms)` + 900 ms health probe timeout + fast loopback refused short-circuit |
| **`workflow_3step_create_plan_exec_events`** | median `4.31 ms`, p95 `2,185.2 ms`, mean `222.56 ms` (`4.5 ops/s`) | median **`3.85 ms`**, p95 **`847.96 ms`**, mean **`98.66 ms`** (**`10.1 ops/s`**) | **2.24× throughput** | Fast offline Ollama fail-fast cuts cold memory-bridge wait during workflow execution |
| **`ipc_named_pipe_hardware_telemetry` (50x cold-inclusive)** | median `0.087 ms`, mean `40.94 ms` (`24.4 req/s`) | median `0.143 ms`, mean **`12.57 ms`** (**`79.6 req/s`**) | **3.26× mean speedup** | Faster offline Ollama probe + `spawn_blocking` isolation for Win32/NVML telemetry |
| **`.NET JSON IPC Envelope + DTO Parse (1.6 KB)`** | `0.042 ms` (`13.1 KB/op`) | **`0.033 ms`** (**`7.1 KB/op`**) | **1.27× faster, -45.8% alloc** | `Encoding.UTF8.GetString` + `GetRawText()` replaced by UTF-8 `Span<byte>` + `JsonElement.Deserialize<T>` |
| **`.NET JSON IPC Envelope + DTO Parse (17.2 KB)`** | `0.453 ms` (`145.9 KB/op`) | **`0.361 ms`** (**`76.6 KB/op`**) | **1.25× faster, -47.5% alloc** | Direct `JsonElement` deserialization in `NamedPipeIpcClient.cs` |
| **`.NET JSON IPC Envelope + DTO Parse (170.9 KB)`** | `3.761 ms` (`1,447.9 KB/op`) | **`1.977 ms`** (**`754.4 KB/op`**) | **1.90× faster, -47.9% alloc** | Eliminated double string allocations & redundant UTF-8 re-tokenization |

---

## 3. Subsystem Profiling Deep Dive

### A. SQLite Structured Memory (`son-memory/src/structured.rs`)
- **Scaling across 1k / 10k / 100k rows:** Single-record keyed lookups stay invariant at **`0.002 ms`** (`~415k ops/s`), filtered category queries stay at **`0.027–0.029 ms`**, and reopen/WAL recovery completes in **`6.25–6.99 ms`** across all three database sizes.
- **8-Thread Concurrent RW (10k rows):** `400` mixed reads/writes finish in **`11.00 ms`** (`36,353.4 ops/s`).
- **Batch Seeding / Indexing:** Added `StructuredMemory::store_facts_batch()` and `VectorStore::upsert_batch()` for single-transaction multi-row ingestion (`~268k–370k rows/s` on structured tables).

### B. Vector Memory (`son-memory/src/vector.rs`)
- **Two-Phase `rowid` Scan + 4-Way Unrolling:** Scanning 100k 768-dimensional vectors drops from `305.76 ms` to **`165.14 ms`** while process RSS remains **`11.98 MB`** (avoiding ~300 MB in-memory copy overhead on a 16 GB laptop).
- **Parallel WAL Readers:** Adding a bounded 6-connection `SQLITE_OPEN_READ_ONLY` WAL pool unlocked **4.83× throughput scaling** (`104.3` → `503.9 scans/s` across 4 reader threads on 10k vectors).
- **Integrity & Filtering:** `query_filtered()` now applies `instr(lower(metadata_json), ?2) > 0` inside SQLite before selecting top-k, and NaN/Inf/alignment checks reject corrupted BLOBs cleanly.

### C. Ollama Inference & Stampede-Safe Embedding Cache (`son-models/src/ollama.rs`)
- **Live Hardware Telemetry (`ollama_installed_models = 9`):**
  - Cold `nomic-embed-text:latest`: `1,527.39 ms` (includes model load/warm-up); cached lookup: **`0.0003 ms`** (`3.26M ops/s`); batch 16 misses: `119.88 ms` (`768` dims).
  - Cold `llama3.2:latest` chat: `4,038.62 ms`; warm chat: **`38.94 ms`**; streaming TTFT: **`18.48 ms`** (`40.05 ms` total, 3 chunks).
- **Stampede Protection:** Concurrent identical cache misses share one `tokio::sync::watch` leader request via `inflight_embeds` with RAII drop cleanup, preventing duplicate GPU/HTTP work while keying entries on `(model, revision, api/embed/v1, normalize, sha256(text))`.

### D. Windows Automation, COM STA & IPC (`son-windows`, `son-ipc`)
- **Telemetry & Process Discovery:** `SystemMonitor::cpu_and_memory()` executes in **`0.075 ms`**, full `SystemMonitor::snapshot()` in **`0.358 ms`**, `NativeProcessManager::is_app_running()` in **`8.21 ms`**, and `list_processes(25)` in **`12.11 ms`**.
- **COM STA (`UiaClient::shared()`):** First call initializing STA + `CUIAutomation`: `36.74 ms`; subsequent lookups: **`0.170 ms`** median (`5,675 ops/s`), now guarded by `GetMessageW` STA message pumping, 10s timeouts, and transparent worker respawn.
- **Screen Capture Environment Note:** GDI `BitBlt` cleanly failed and was skipped in non-interactive headless session 15 (`BitBlt failed in session 15 ... The handle is invalid`); interactive desktop capture remains covered by interactive release validation (`23.11 ms` WinRT OCR in [PERFORMANCE_OPTIMIZATION_REPORT.md](file:///C:/AI/SON/docs/PERFORMANCE_OPTIMIZATION_REPORT.md)).
- **IPC Transport Latencies:** Named Pipe `ping` RTT **`0.017 ms`** (`52,428.8 req/s`), `1 KB` **`0.024 ms`**, `16 KB` **`0.042 ms`**, `256 KB` **`0.914 ms`**, `2 MB` **`5.967 ms`**; WebSocket `0.046 ms`; HTTP `0.073 ms`.

### E. WPF Desktop (`SON.Desktop`)
- Eliminated UTF-8 `string` + `GetRawText()` double deserialization across `NamedPipeIpcClient.cs`, cutting GC allocations by **45.8%–47.9%** across 1.6 KB–171 KB payloads (`DesktopBenchmarks.cs`).
- Added incremental `sinceSeq` event polling (`_lastEventSeq`) in [`WorkflowViewModel.cs`](file:///C:/AI/SON/SON.Desktop/ViewModels/WorkflowViewModel.cs) so polling active workflows appends only new events instead of clearing and re-populating `SelectedEvents` every 2 seconds.
- ViewModel navigation across 1,000 page switches averaged **`0.0545 ms/op`**; filtering 1,000 workflows in `WorkflowViewModel` averaged **`0.057 ms/op`**.
