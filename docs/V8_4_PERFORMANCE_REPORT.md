# SON V8.4 — Measured Performance & Resource Report

**Date:** 2026-12-27  
**Environment:** Windows 11 x64, AMD Ryzen 7 7840HS, NVIDIA RTX 4060 Laptop GPU (8,188 MiB VRAM), 15.3 GB usable RAM, local Ollama `qwen3.5:4b`.  
**Build tested:** Debug (`target\debug\son-backend.exe` + `SON.Desktop\bin\Debug\net8.0-windows\SON.Desktop.exe`). Release timings were NOT measured in V8.4 because accepted V8.3.1 Release artifacts were left untouched.

## 1. End-to-End Multi-App Latency Measurements (Real Tool Runs)

| Operation | Run 1 | Run 4 (5/6) | Final Run 5 (6/6) | Notes |
|---|---|---|---|---|
| Demo A `qwen3.5:4b` plan (CDP → LLM) | `13,695.0 ms` (cold) | `2,824.5 ms` (warm) | **`2,547.7 ms`** (warm) | Model load accounts for cold-start delta |
| Demo A `create_file` write | `5.0 ms` | `1.3 ms` | **`2.5 ms`** | Approved ExecutionRouter write |
| Demo A `read_file` SHA-256 verify | `1.3 ms` | `0.8 ms` | **`0.9 ms`** | Independent disk read-back |
| Demo B `qwen3.5:4b` plan (doc → LLM) | `1,519.4 ms` | `1,491.8 ms` | **`1,548.4 ms`** | Consistent warm local inference |
| Demo C cross-app plan (`use_llm: false`) | — | `1,978.3 ms` | **`1,831.0 ms`** | Includes live Explorer UIA read (`496` chars) |
| Demo C Explorer → Notepad UIA transfer + verify | — | `4,056.3 ms` | **`5,614.0 ms`** | Includes UIA focus/typing + readback verify (`861` chars) |
| Demo F Kill Switch (incl. Chrome close) | `347.2 ms` | `6,808.8 ms` (outlier) | **`96.6 ms`** | Outlier occurred during Chrome/child teardown stall |

## 2. Live Hardware Telemetry Observed in Connected WPF Screenshot

Captured verbatim in [v84_live_multi_app_dark.png](file:///C:/AI/SON/docs/evidence/v84_computer_use/v84_live_multi_app_dark.png) while `Live Session` was observing (capture OFF, no model actively swapping):

- **GPU VRAM:** `4,894 / 8,188 MiB` (system-wide, including pre-existing processes & OS)
- **GPU Utilization / Temp:** `2% · 50 °C`
- **System RAM:** `12.8 / 15.3 GB` (noting three pre-existing Release `SON.Desktop.exe` instances + Release backend + Ollama were running concurrently during test)
- **Model Swaps / Frame Drops:** `0 / 0`
- **Capture / UIA / OCR (idle, screen OFF):** `0.0 ms` / `0 / 0 ms`

## 3. Build & Test Execution Times

- `dotnet build SON.Desktop -c Debug --no-restore`: `12.37 s` (`0` warnings, `0` errors)
- `dotnet test SON.Desktop.Tests -c Debug --no-restore`: `5 s` (`93/93` passed)
- `cargo test -p son-core --lib`: `1.36 s` (`19/19` passed)
- `cargo test -p son-core --test v82_multimodal_skydive`: `0.08 s` (`6/6` passed)
- `cargo test -p son-core --test v83_routing_and_workflows`: `0.09 s` (`6/6` passed)
- `cargo test -p son-core --test v84_multi_app_computer_use`: `0.01 s` (`4/4` passed)
- `cargo test -p son-windows --lib`: `1.61 s` (`19/19` passed)
- `cargo test -p son-browser --lib`: `0.12 s` (`4/4` passed)
- `cargo test -p son-voice --lib`: `35.93 s` (`9/9` passed, includes real Piper/STT roundtrip)
- `cargo clippy --workspace --all-targets -- -D warnings`: `2.95 s` incremental (`0` warnings)
- `cargo build --bin son-backend`: `49.79 s` incremental
