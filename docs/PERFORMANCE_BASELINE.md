# SON V4.3 — Performance Baseline & Hardware Budget Specification

**Audit Date:** December 2, 2026  
**Repository:** `C:\AI\SON` (branch `rustification`)  
**Target Platform:** Windows 11 x64 | AMD Ryzen 7 7840HS | NVIDIA GeForce RTX 4060 Laptop GPU (8 GB VRAM, 95% ceiling) | 16 GB RAM  
**Primary Runtime:** Native Rust backend (`apps/son-backend`, 18 workspace crates) + .NET 8 WPF Desktop (`SON.Desktop`)

> [!NOTE]
> **Historical Pre-Rustification Note:** Legacy Python baselines mentioned in pre-migration V3 guides are marked **historical / non-comparable** because those Python modules were retired prior to V4.3. All Rust and .NET baselines below are directly measured from the current native codebase (`eb9f4ef` vs V4.3 pass) using deterministic fixtures.

---

## 1. Live Process Footprint (Observed Unmodified Desktop Session)

Captured via `Get-Process` before making V4.3 optimizations:

| Process | PID | CPU Time (s) | Working Set (MB) | Private Memory (MB) | Notes |
|---|---:|---:|---:|---:|---|
| `son-backend.exe` | 62716 | 59.73 | 17.36 | 37.53 | Release backend serving live desktop (`C:\Users\piyush\AppData\Local\SON`) |
| `SON.Desktop.exe` | 60864 | 56.95 | 52.48 | 190.26 | Release WPF client connected via Named Pipe |
| `ollama.exe` / `ollama app` | 24060 / 17520 | 5.25 / 0.27 | 24.18 / 10.79 | 70.49 / 52.45 | Local Ollama daemon (`9` models installed) |

Benchmark runner peak RSS (`bench_v4_3_suite.exe`, PID `73976`, including `100,000` 768-d vectors in SQLite WAL): **`8.78 MB` initial → `11.98 MB` after 100k vector scan → `53.00 MB` final peak** (including full `SonOrchestrator` + HTTP/WS/NamedPipe IPC servers).

---

## 2. Verified SQLite Runtime Configuration & Durability Analysis

Per-connection PRAGMAs verified **at runtime on active handles** (`runtime_pragmas()`):

| Store | `journal_mode` | `synchronous` | `busy_timeout` | `cache_size` | `temp_store` | `mmap_size` | Checkpoint |
|---|---|---:|---:|---:|---:|---:|---|
| `StructuredMemory` (`son_structured.db`) | `wal` | `1` (`NORMAL`) | `5000 ms` | `10000` pages (~40 MB) | `2` (`MEMORY`) | `67,108,864` (64 MB) | `wal_checkpoint(PASSIVE)` + auto `1000` |
| `VectorStore` write + read pool (`son_vectors.db`) | `wal` | `1` (`NORMAL`) | `5000 ms` | `16384` pages (~64 MB) | `2` (`MEMORY`) | `268,435,456` (256 MB) | `wal_checkpoint(PASSIVE)` + auto `1000` |
| `WorkflowStore` (`son_workflows.db`) | `wal` | `1` (`NORMAL`) | `5000 ms` | default | `2` (`MEMORY`) | — | WAL transactional |
| `AutomationStore` (`son_automations.db`) | `wal` | `1` (`NORMAL`) | `5000 ms` | `10000` pages | `2` (`MEMORY`) | `67,108,864` (64 MB) | WAL transactional |

### Concurrency & Durability Rationale
1. **Why `synchronous = NORMAL` in WAL mode?** In SQLite WAL mode, `NORMAL` guarantees ACID durability against application crashes and avoids extra `fsync` per transaction on the `-wal` file, syncing cleanly on WAL checkpoints without corrupting the database. Explicit `checkpoint_wal()` is exposed for clean shutdown/maintenance.
2. **Read/Write Separation (`VectorStore`):** `VectorStore` serializes mutations through a persistent `Mutex<Connection>` while routing read-only vector scans through a bounded pool (`MAX_READ_POOL_CONNS = 6`) of `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX` WAL connections so concurrent semantic searches scale across Ryzen 7 7840HS CPU cores without write-mutex stalls.
3. **Async Executor Isolation:** Blocking SQLite and Win32/NVML FFI calls inside IPC (`memory_list`, `memory_delete`, `memory_search`, `hardware_telemetry`) and orchestration RAG retrieval (`orchestrator.rs`) run via `tokio::task::spawn_blocking` so concurrent HTTP/NamedPipe/WebSocket tasks never starve Tokio worker threads.

---

## 3. Baseline Latency & Throughput Summary (Release Build, V4.3)

| Subsystem / Operation | Cold / First | Warm Median | P95 | Throughput |
|---|---:|---:|---:|---:|
| **SQLite `init` + schema (10k DB)** | `6.49 ms` | `6.69 ms` reopen | — | — |
| **SQLite `store_fact` single insert (10k)** | — | `0.050 ms` | `0.146 ms` | `15,311.6 ops/s` |
| **SQLite `get_preference` lookup (100k)** | — | `0.002 ms` | `0.003 ms` | `415,282.4 ops/s` |
| **SQLite `get_facts(category, 50)` (10k)** | — | `0.027 ms` | `0.030 ms` | `36,421.9 ops/s` |
| **SQLite 8-thread concurrent RW (400 ops, 10k)** | — | — | — | `36,353.4 ops/s` (`11.00 ms` total) |
| **Vector Top-K (`1k`, dim `768`)** | — | `0.470 ms` | `0.555 ms` | `2,096.7 scans/s` |
| **Vector Top-K (`10k`, dim `768`)** | — | `6.927 ms` | `7.841 ms` | `141.1 scans/s` |
| **Vector 4-thread concurrent (`40` scans, `10k`)** | — | — | — | `503.9 scans/s` (`79.38 ms` total) |
| **Vector Top-K (`100k`, dim `768`)** | — | `165.138 ms` | `182.686 ms` | `5.9 scans/s` |
| **Ollama `embed` (`nomic-embed-text:latest`)** | `1,527.39 ms` | `0.0003 ms` (cache hit) | — | `3,260,515 hits/s` |
| **Ollama `embed` batch 16 misses** | — | `119.88 ms` | — | `133.5 inputs/s` |
| **Ollama `chat` (`llama3.2:latest`)** | `4,038.62 ms` | `38.94 ms` (`18.48 ms` TTFT) | — | — |
| **Ollama offline loopback probe (`127.0.0.1:9`)** | `607.78 ms` | `0.0 ms` (30s cache) | — | — |
| **Workflow 3-step DAG (`create+plan+exec+events`)** | — | `3.849 ms` | `847.964 ms` | `10.1 workflows/s` |
| **Tool registry `to_ollama_tools()` cached** | — | `0.001 ms` | `0.001 ms` | `1,879,346 calls/s` |
| **Host Telemetry (`SystemMonitor::cpu_and_memory`)** | — | `0.075 ms` | `0.182 ms` | `10,810.0 ops/s` |
| **UIA shared COM STA lookup (`UiaClient::shared`)** | `36.740 ms` | `0.170 ms` | `0.219 ms` | `5,675.0 ops/s` |
| **Named Pipe `ping` RTT** | `0.099 ms` conn | `0.017 ms` | `0.027 ms` | `52,428.8 req/s` |
| **Named Pipe `hardware_telemetry`** | — | `0.143 ms` | `0.403 ms` | `79.6 req/s` (mean `12.57 ms` w/ cold probe) |
| **Named Pipe `256 KB` / `2 MB` round-trip** | — | `0.914 ms` / `5.967 ms` | `1.025 ms` / `7.113 ms` | `1,165.3` / `168.5 req/s` |
| **HTTP IPC `ping` RTT / WebSocket `ping` RTT** | — | `0.073 ms` / `0.046 ms` | `0.119 ms` / `0.080 ms` | `12,608.4` / `19,731.6 req/s` |

---

## 4. V4.3 Correctness & Reliability Guarantees

- **Vector BLOB Integrity:** Strict dimension match, 4-byte alignment verification, and `is_finite()` validation on both query and stored vectors; NaN/Inf/truncated/dimension-mismatched records are deterministically skipped. Exact top-5 scores match an `f64` reference within `< 1e-5`.
- **Metadata Filter Completeness:** `VectorStore::query_filtered` pushes substring filtering into the SQLite scan (`instr(lower(metadata_json), ?2) > 0`) rather than post-filtering only the top 200 unfiltered vectors.
- **Embedding Cache Identity & Anti-Stampede:** `EmbedCacheKey` binds `model`, `revision`, `api/embed/v1`, `normalize`, and SHA-256 `text_hash`, skips texts `> 256 KiB` from LRU eviction pressure, rejects non-finite vectors, tracks hit/miss/eviction/coalesced/invalidation counters, and coalesces concurrent identical misses via `tokio::sync::watch` singleflight.
- **COM STA Affinity:** `UiaClient::shared()` owns a dedicated STA worker initialized with `CoInitializeEx(COINIT_APARTMENTTHREADED)`, creates its message queue (`PeekMessageW`) before publishing its thread ID, pumps messages via `GetMessageW`, enforces a `10s` reply timeout, respawns transparently on disconnect, and cleans up via `WM_QUIT` + `CoUninitialize()` on drop for owned instances.
