# SON V4.5 — Reliability Baseline & V4.4 Delta Investigation

**Investigation Date:** December 2, 2026  
**Repository:** `C:\AI\SON` (branch `rustification`, live desktop session untouched)  
**Target Hardware:** Windows 11 x64 | AMD Ryzen 7 7840HS | NVIDIA GeForce RTX 4060 Laptop GPU (8 GB VRAM) | 16 GB RAM

---

## 1. Investigation of V4.4 Cold-Bootstrap Delta (`30.10 ms` vs `40.97 ms`)

`bench_v4_3_suite.exe` (`--release`) measures a single (`n=1`) `SonOrchestrator::bootstrap()` call inside a newly created temporary directory (`cold_bootstrap`), creating four fresh SQLite WAL databases (`son_structured.db`, `son_vectors.db`, `son_workflows.db`, `son_automations.db`), loading skill manifests, initializing NVML (`GpuManager::new()`), registering native tools, and reconciling workflow startup recovery.

| Run | Profile | Config Load (`cfg`) | Cold Bootstrap | Warm Bootstrap | Notes |
|---|---|---:|---:|---:|---|
| Pre-V4.4 Baseline (PID `28360`) | Release | `1.95 ms` | `30.10 ms` | `85.34 ms` | Initial baseline |
| Post-V4.4 Run #1 (PID `56796`) | Release | `1.54 ms` | `40.97 ms` | `57.85 ms` | Cold NTFS/SQLite creation variance |
| V4.5 Audit Repeat #1 | Release | `1.34 ms` | `36.62 ms` | `74.46 ms` | Same post-V4.4 binary |
| V4.5 Audit Repeat #2 | Release | `1.35 ms` | **`30.07 ms`** | `71.37 ms` | Matches pre-V4.4 `30.10 ms` |

**Finding:** The `30.10 ms` -> `40.97 ms` difference is **normal `n=1` cold NTFS/WAL file-creation and `Nvml::init()` driver-handle variance**, not a persistent code regression (`30.07 ms` vs `30.10 ms` on repeat measurement). Furthermore, `GpuManager::new()` initializes `Nvml::init()` synchronously on every orchestrator construction even when repeated inside the same process.

---

## 2. Live Unmodified Session Audit & Background Tasks

Observed live processes on host (`21:35:04` startup, pre-V4.4 running binaries preserved untouched):

| Process | PID | CPU @ `22:04` | CPU @ `23:18` | Working Set | Threads | Handles |
|---|---:|---:|---:|---:|---:|---:|
| `son-backend.exe` | 62716 | `59.73 s` | `168.00 s` | `14.75 MB` | 21 | 350 |
| `SON.Desktop.exe` | 60864 | `56.95 s` | `125.39 s` | `39.80 MB` | 21 | 590 |
| `ollama.exe` | 24060 | `5.25 s` | `14.92 s` | `28.57 MB` | 25 | 504 |

**Audited Runtime Gaps Addressed in V4.5:**
1. [`RuntimeSupervisor`](file:///C:/AI/SON/crates/son-runtime/src/supervisor.rs) tracks background tasks in a `JoinSet`, but lacks per-task lifecycle states (`Starting`/`Running`/`Degraded`/`Restarting`/`Failed`/`Disabled`), heartbeats, failure counts, exponential backoff with jitter, circuit breaking on permanent errors, and manual restart controls.
2. [`HealthMonitor`](file:///C:/AI/SON/crates/son-runtime/src/health.rs) tracks 7 services with 4 basic states (`Online`, `Offline`, `Degraded`, `Unknown`) and lacks liveness vs readiness vs capability separation across all 19 SON subsystems.
3. [`son-telemetry`](file:///C:/AI/SON/crates/son-telemetry/src/lib.rs) records operation latency histograms (`PerformanceMetrics`) and writes daily `son.log`, but lacks a queryable bounded ring buffer of redacted structured diagnostic records, correlation IDs across WPF -> IPC -> Workflow -> Tool, slow-operation counters, and local redacted support bundle export.
4. No shared [`CircuitBreaker`](file:///C:/AI/SON/crates/son-runtime/src/lib.rs) state machine (`Closed`/`Open`/`HalfOpen`) guards flaky dependencies (Ollama, MCP servers, browser CDP) or enforces idempotency-safe retry classification.
5. `BackendProcessManager.cs` + `MainWindowViewModel.cs` automatically restart `son-backend.exe` once after 750 ms on unexpected exit without a bounded restart budget or crash-loop circuit breaker if the backend exits due to configuration/auth errors.
6. `SON.Desktop` lacks a dedicated System Health & Diagnostics workspace showing per-component readiness, capabilities, circuit breakers, recent errors, and user-approved support bundle export.
7. `screen_capture_primary_jpeg` cannot capture in non-interactive session 15 (`BitBlt` invalid handle `0x80070006`); V4.5 keeps this fail-closed and classifies desktop capture availability cleanly without marking it healthy in headless sessions.
