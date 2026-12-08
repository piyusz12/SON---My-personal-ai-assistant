# SON V6.0 Performance & Resource Report (`PERFORMANCE_REPORT`)

Measured on Windows 11 x64 target workstation (AMD Ryzen 7 7840HS, NVIDIA GeForce RTX 4060 Laptop GPU 8188 MB VRAM, 16 GB RAM).

## 1. Binary & Bundle Footprints (`dist/SON-V6.0-*`)

| Artifact | Measured Size / Count |
|---|---|
| `son-backend.exe` (Rust Release binary) | **33.55 MB** |
| `SON.Desktop.exe` (.NET 8 Win-x64 launcher) | **0.27 MB** |
| `SON-V6.0-Release` directory (self-contained runtime + Python + templates) | **515 files / 196.45 MB** |
| `SON-V6.0-Portable-x64.zip` | **87,094,002 bytes (~83.06 MiB)** |
| `SON-V6.0-Setup-x64.exe` (Inno Setup 6.7.3) | **59,991,448 bytes (~57.21 MiB)** |

## 2. Observed Execution & Startup Timings

| Operation | Observed Time | Notes |
|---|---|---|
| `son-backend.exe --check-config` (Release) | **26 ms** | Exit code 0; validates config schema and paths without booting runtime subsystems |
| `son-backend.exe --health` (Release, cold isolated dir) | **746 ms** | Boots runtime, initializes SQLite WAL, GPU telemetry (`7587/8188 MB` available), Windows UIA STA worker, WinRT OCR (`true`), audio devices (`in=3, out=3`), SAPI TTS (`2 voices`), then executes clean graceful shutdown |
| WPF Visual QA (`SON.Desktop.exe --visual-qa-dir=...`) | **19,435 ms** | Launches Desktop UI + backend IPC supervisor, captures 33 full-window PNGs (15 Obsidian Dark + 15 Porcelain Light at `1366x840`, + 3 compact `1280x720`), shuts down cleanly with exit code 0 |
| `son-ipc` V6.0 Scenario Suite (`agent_v6_scenarios`) | **0.54 s** (debug) | Exercises Scenarios A–H, loop guard, SQLite WAL leases, Win32 Job Objects, and `axum` mock connector flows |
| `son-ipc` Performance & Governor Suite (`performance_v4_4_scenarios`) | **1.91 s** (debug) | Confirms adaptive idle background loop sleeps (`<= 1` idle tick in `1.6s`) and dynamic `2048`-token context degradation under critical RAM/VRAM telemetry |
| `SON.Desktop.Tests` (`.NET 8 Release`, 80 tests) | **4 s** | Covers ViewModels, IPC mock protocol, V5.2 design system, and V6.0 Coworker UI |
| Python Sidecar Tests (`uv run pytest -q`, 8 tests) | **1.76 s** | Verified clean alongside `ruff check .` |
| Local Ollama Streaming Smoke (`qwen3-vl:8b`) | **15,201.9 ms TTFT / 15,240.5 ms total** | Live host cold-start model streaming response |

## 3. Adaptive Resource Governance Limits Verified

- Under simulated `Critical` pressure (`96%` CPU, `15/16 GB` RAM, `7900/8188 MB` VRAM), `ModelManager` automatically downshifts conversation context windows from `4096` to `2048` and pauses new heavy model loads.
- Background automation uses adaptive backoff instead of tight polling (`<= 1` idle wakeup in `1.6s`).
- Child shell processes, Chromium browser sessions, and stdio MCP servers attach `WinJobObject` termination-on-close (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) to prevent orphaned resource leaks.
