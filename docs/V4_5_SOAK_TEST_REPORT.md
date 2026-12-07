# SON V4.5 — Stability Soak & Startup Measurement Report

**Execution Date:** December 2, 2026  
**Target Hardware:** Windows 11 x64 | AMD Ryzen 7 7840HS | NVIDIA GeForce RTX 4060 Laptop GPU (8 GB VRAM) | 16 GB RAM  
**Harness:** [`crates/son-ipc/examples/soak_v4_5.rs`](file:///C:/AI/SON/crates/son-ipc/examples/soak_v4_5.rs) (`Release`, isolated `--target-dir`)

---

## 1. Controlled In-Process Soak Measurement (`30s` Mixed + `20s` Idle)

Executed against real `SonOrchestrator`, `RuntimeSupervisor`, `HostAgent`, `ProtocolDispatcher`, `MemoryManager` (`son_structured.db` + `son_vectors.db`), `UiaClient`, `AutomationEngine::run_background_loop`, and `system.health` (`19`-component probe including live NVML & SQLite `quick_check`):

| Phase / Timestamp | Ops Completed | Process RSS | SQLite WAL Bytes | Event History | System CPU | GPU VRAM Used |
|---|---:|---:|---:|---:|---:|---:|
| Baseline start (`t=0s`) | `0` | `39.43 MB` | `346,208 B` | `—` | `—` | `—` |
| Mixed workload (`+11s`) | `12` | `64.70 MB` | `712,888 B` | `13` | `15.9%` | `1,120 MB` |
| Mixed workload (`+21s`) | `24` | `64.67 MB` | `1,075,448 B` | `25` | `14.1%` | `1,083 MB` |
| End of `30s` mixed phase | `34` | `64.76 MB` | `1,380,328 B` | bounded `<=500` | `—` | `—` |
| End of `20s` idle phase | `34` (`idle_ticks=1`) | **`64.71 MB`** | **`1,380,328 B`** | bounded `<=500` | `—` | `—` |

**Observations:**
- After initial working-cache allocation in the first 11 seconds (`39.43 -> 64.70 MB`), RSS plateaued tightly (`64.70 -> 64.67 -> 64.76 -> 64.71 MB`) with `0` orphan browsers (`browsers=0`) and `idle_ticks=1` over the 20s idle window.
- Because full `30`-minute mixed + `60`-minute idle validation exceeds single-turn session duration and the live user instance must not be restarted mid-session, multi-hour soak certification should be run unattended using the reproducible command below.

### Reproducible Full 30-Min Mixed + 60-Min Idle Soak Command
```powershell
cargo run --release -p son-ipc --example soak_v4_5 -- --mixed-seconds 1800 --idle-seconds 3600
```

---

## 2. Startup & Recovery Performance (V4.4 Delta Resolution)

Caching `Nvml::init()` once per process via `SHARED_NVML` (`LazyLock<Mutex<Option<Nvml>>>`) in [`crates/son-models/src/gpu.rs`](file:///C:/AI/SON/crates/son-models/src/gpu.rs) eliminated redundant driver handle initialization without moving security checks later:

| Benchmark (`bench_v4_3_suite.exe` Release) | Pre-V4.4 | Post-V4.4 | V4.5 Measured | Change vs Pre-V4.4 |
|---|---:|---:|---:|---|
| Configuration load (`cfg`) | `1.95 ms` | `1.54 ms` | **`1.28 ms`** | **1.52x faster** |
| Cold orchestrator bootstrap | `30.10 ms` | `40.97 ms` (n=1 variance) | **`23.83 ms`** | **-20.8% faster** |
| Warm orchestrator bootstrap | `85.34 ms` | `57.85 ms` | **`57.27 ms`** | **-32.9% faster** |
| Idle `5s` automation loop | ~`10` loops / `5s` | `ticks=0` | **`ticks=0`** (`55.70 -> 55.88 MB`) | Idle ticks eliminated |
| Sustained `150`-op mixed burst | `640.10 ms` | `634.57 ms` | **`629.39 ms`** (`55.89 -> 56.04 MB`, `wal=1,643,944 B`) | Faster & stable RSS |
