# Performance, Resource & Stress QA Test Results (Phase 14)

- **Test Environment:** Windows 11 x64 | AMD Ryzen 7 7840HS-class (16 logical CPUs, 15.3 GB RAM) | NVIDIA GeForce RTX 4060 Laptop GPU (8188 MiB VRAM)
- **Status:** **PASS**

## Empirically Measured Benchmarks

| Metric | Workload / Condition | Measured Result |
|---|---|---|
| **Release Backend Config Cold Check** | `target\release\son-backend.exe --root-dir <tmp> --check-config` | **57.81 ms** (Exit 0) |
| **Named Pipe IPC Roundtrip Latency (50x)** | Authenticated `ping` over `\\.\pipe\son_qa_perf_<pid>` (`qa_system_validation`, 50 iterations) | **p50 = 0.085 ms**, **p95 = 0.126 ms**, **max = 0.442 ms** |
| **Live WPF Visual QA Boot + 33 Captures** | `SON.Desktop.exe --visual-qa-dir=...` spawning `son-backend.exe` + rendering 33 passes (15 Dark + 15 Light + 3 Compact) | **17.65 s** total (`ExitCode = 0`, 0 crashes) |
| **Concurrent Multi-Profile IPC Load** | 24 concurrent `tokio::spawn` `memory.add` + `memory.list_all` + `goal.list` calls on SQLite WAL (`qa_system_validation`) | **100% succeeded**, 0 lock errors |
| **Live Ollama Streaming (`qwen3-vl:8b`)** | Warm RTX 4060 GPU (`live_providers`) | **TTFT = 6,710.2 ms**, **total = 6,746.6 ms** |
| **Live Ollama Streaming (`llama3.2:latest`)** | Cold model swap into 8 GB VRAM (`qa_system_validation`) | **TTFT = 22,180.8 ms**, **total = 22,233.8 ms** |
| **Adaptive Idle Scheduler Overhead** | 1.6s idle background loop (`performance_v4_4_scenarios`) | `<= 1` idle wakeup tick |
| **VRAM Pressure Safety (`ResourceGovernor`)** | Observed live laptop GPU pressure at 7,684 / 8,188 MiB (93.8%) during initial visual run vs 848 / 8,188 MiB (10.4%) post-unload | Dynamically transitioned `auto -> balanced`, safely blocking expensive loads above cap and recovering back to `healthy` once VRAM cleared |
