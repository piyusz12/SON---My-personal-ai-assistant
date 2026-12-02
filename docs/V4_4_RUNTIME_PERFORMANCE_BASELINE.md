# SON V4.4 — Runtime Performance Baseline (Pre-V4.4 Optimization)

**Measurement Date:** December 2, 2026  
**Repository:** `C:\AI\SON` (`rustification`, after V4.3 pass)  
**Target Hardware:** Windows 11 x64 | AMD Ryzen 7 7840HS | NVIDIA GeForce RTX 4060 Laptop GPU (8 GB VRAM) | 16 GB RAM  
**Benchmark Runs Captured:** `bench_v4_3_suite.exe` (Release, PID `28360`) + Live Unmodified Desktop Observation (`son-backend.exe` PID `62716`, `SON.Desktop.exe` PID `60864`, `ollama.exe` PID `24060`)

> [!NOTE]
> **Measurement Scope Disclosure:** Controlled 1-minute/5-minute/10-minute/30-minute idle & sustained benchmarks are scoped honestly below. For long-window idle behavior, live unmodified desktop processes running continuously (`52+` minutes) were directly observed alongside a deterministic `5s` in-process automation loop sample and a `150`-operation sustained mixed workload.

---

## 1. Cold & Warm Startup Profiles

Measured via `bench_v4_3_suite.exe` (PID `28360`, Release):

| Stage / Phase | Measured Latency | Notes |
|---|---:|---|
| Configuration load (`SonConfig::load`) | `1.95 ms` | Loads `son.toml`, `app_settings.json`, env overrides, validates bounds |
| Cold `SonOrchestrator::bootstrap` | `30.10 ms` | Opens L1/L2/L3 DBs, registers native tools & skills, initializes Workflow + Automation + Browser + Voice + Vision |
| Re-open `SonOrchestrator::bootstrap` on warm DB dir | `85.34 ms` | Includes SQLite WAL recovery & workflow/automation state inspection while prior instance handles are active |
| Named Pipe client connect (`\\.\pipe\...`) | `0.124 ms` | Instant loopback Named Pipe open |
| UIA shared STA worker first call | `31.824 ms` | Includes COM STA apartment + `CUIAutomation` creation |
| Offline Ollama health probe (dead port) | `613.55 ms` | Loopback `connect_timeout(600 ms)` short-circuit (cached for `30s`) |

---

## 2. Idle Operation Profile

### 2.1 Live Unmodified Session (Release `son-backend.exe` + `SON.Desktop.exe`)
Observed across two snapshots separated by **22 minutes 48 seconds** (`22:04:42` → `22:27:30`) while idle on Windows 11:

| Process | PID | CPU @ `22:04` | CPU @ `22:27` | Delta CPU (22.8 min) | Threads | Handles | Working Set | Private Bytes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `son-backend.exe` | 62716 | `59.73 s` | `92.78 s` | **`+33.05 s`** (~2.42% 1-core continuous) | 20 | 347 | `17.68 MB` | `37.94 MB` |
| `SON.Desktop.exe` | 60864 | `56.95 s` | `81.17 s` | **`+24.22 s`** (~1.77% 1-core continuous) | 22 | 597 | `29.72 MB` | `186.88 MB` |
| `ollama.exe` | 24060 | `5.25 s` | `8.83 s` | `+3.58 s` | 25 | 500 | `28.52 MB` | `73.18 MB` |

**Root Cause Identified in Source Audit:**
1. [`AutomationEngine::run_background_loop`](file:///C:/AI/SON/crates/son-automation/src/engine.rs#L1928-L2040) runs a fixed **`500 ms`** `tokio::time::interval`, invoking `store.list_routines()` on every loop cycle + `tick_once()` (`is_global_paused()`, `list_queued_triggers()`, `list_routines()`) even when zero routines exist or next scheduled execution is hours away (~40 SQLite calls per 5 idle seconds).
2. [`HomeViewModel`](file:///C:/AI/SON/SON.Desktop/ViewModels/HomeViewModel.cs) and [`AutomationViewModel`](file:///C:/AI/SON/SON.Desktop/ViewModels/AutomationViewModel.cs) poll IPC unconditionally every `2000 ms` / `3000 ms`, rebuilding full `ObservableCollection` sets even when unchanged or minimized.

### 2.2 Controlled 5-Second Idle Automation Loop (In-Process Release)
- RSS before `5s` idle automation loop: **`55.43 MB`** → after: **`55.59 MB`**.

---

## 3. Normal Interactive Profile

| Operation | Cold / First | Warm Median | P95 | Throughput |
|---|---:|---:|---:|---:|
| Named Pipe `ping` RTT | `0.124 ms` conn | `0.024 ms` | `0.034 ms` | `41,168.4 req/s` |
| Named Pipe `hardware_telemetry` | `12.64 ms` mean w/ probe | `0.154 ms` | `0.427 ms` | `79.1 req/s` |
| HTTP `/ipc` `ping` / WebSocket `/ws` `ping` | — | `0.106 ms` / `0.051 ms` | `0.149 ms` / `0.090 ms` | `8,967.1` / `16,781.9 req/s` |
| SQLite preference lookup (`100k` rows) | — | `0.002 ms` | `0.003 ms` | `420,875.4 ops/s` |
| SQLite filtered `get_facts` (`10k` rows) | — | `0.026 ms` | `0.028 ms` | `37,947.8 ops/s` |
| Ollama `llama3.2:latest` chat (cold → warm) | `4,790.81 ms` | `40.34 ms` | — | Stream TTFT `21.31 ms` |
| Ollama `nomic-embed-text:latest` (cold → hit) | `1,731.16 ms` | `0.0002 ms` (LRU hit) | — | `4,591,368 hits/s` |
| Tool schema `to_ollama_tools()` (cached) | — | `0.001 ms` | `0.001 ms` | `1,430,001.4 ops/s` |
| UIA repeated lookup (`UiaClient::shared`) | `31.824 ms` | `0.239 ms` | `0.274 ms` | `4,132.7 ops/s` |

---

## 4. Intensive & Sustained Profiles

| Workload | Measured Metric | Memory / Storage Growth |
|---|---|---|
| Vector Top-5 scan (`1k` / `10k` / `100k`, 768-d) | `0.449 ms` / `6.222 ms` / `201.243 ms` median | RSS `11.48 → 11.60 → 12.22 MB` |
| Vector 4-thread concurrent (`40` scans @ `10k`) | `77.16 ms` total (**`518.4 scans/s`**) | Zero read-mutex serialization |
| Ollama batch embed (`16` unique misses, 768-d) | `114.48 ms` | Single batched HTTP call |
| Workflow 3-step DAG (`create+plan+exec+events`) | `5.361 ms` median (`p95 923.79 ms` on cold offline probe) | `10.2 workflows/s` |
| `SystemMonitor::cpu_and_memory` / `snapshot` | `0.130 ms` / `0.387 ms` | Reusable `System` handle |
| `NativeProcessManager::is_app_running` / `list(25)` | `9.566 ms` / `12.134 ms` | Bounded process specifics |
| Named Pipe `256 KB` / `2 MB` payload RTT | `0.844 ms` / `6.799 ms` | `1,172.8` / `147.8 req/s` |
| Sustained 150-op mixed write/vector/IPC burst | `640.10 ms` total | RSS `55.59 → 55.68 MB` (`+0.09 MB`); WAL `1,643,944` bytes |

---

## 5. Identified Gaps Addressed in V4.4
1. **No Central Adaptive Resource Governor:** Concurrency, batching, model loads, and polling did not adapt to `Auto` / `Balanced` / `Performance` / `BatterySaver` modes or CPU/RAM/VRAM pressure states.
2. **Unnecessary 500 ms Idle Automation Polling:** `AutomationEngine::run_background_loop()` polled SQLite even with zero active/due routines.
3. **No Model-Load Stampede Coordination or Task Context Sizing:** Concurrent callers needing cold Ollama models lacked load coalescing, and chat requests always passed static `config.models.context_window`.
4. **Full Collection Refresh in `AutomationViewModel` & Fixed Telemetry Timers in WPF:** `AutomationViewModel` cleared and rebuilt collections every 3s even on unchanged snapshots; WPF timers didn't adapt cadence to governor mode or window minimization.
