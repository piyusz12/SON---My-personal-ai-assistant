# SON V7.0 — Performance & Hardware Discipline Report

**Date:** 2026-12-23  
**Hardware:** AMD Ryzen 7 7840HS (`8C/16T`), NVIDIA RTX 4060 Laptop GPU (`8,188 MiB` VRAM), `16 GB` RAM, Windows 11 Build `26300`

## 1. Measured V7 Runtime Results (Release `son-backend.exe`)

| Metric | Measured Value | Source |
|---|---|---|
| Kill Switch (`band karo` via voice route, idle subsystems) | **`0.1 ms`** | `verify_v7_live_ipc.py` |
| Kill Switch (`live.kill_switch` explicit IPC, idle subsystems) | **`0.1 ms`** | `verify_v7_live_ipc.py` |
| Screen capture baseline (`BitBlt` primary JPEG) | `35.392 ms` median (`26.9 FPS` raw ceiling) | V6 verified benchmark |
| UIA repeated control lookup | `26.240 ms` median (`37.1 ops/s`) | V6 verified benchmark |
| Named Pipe ping RTT | `0.017 ms` median | V6 verified benchmark |
| `qwen3-vl:8b` (`2048` ctx) VRAM residency | `7,684 MiB` used (`273 MiB` free) | V6 verified benchmark |
| `son-windows` unit test suite (19 tests incl. monitor enum) | `0.24 s` | `cargo test -p son-windows --lib` |
| `son-vision` unit test suite (4 tests incl. dedup & latest-slot) | `0.01 s` | `cargo test -p son-vision --lib` |
| `son-core` unit test suite (19 tests incl. SQLite restart) | `0.57 s` | `cargo test -p son-core --lib` |
| `son-ipc` unit test suite (5 tests incl. Named Pipe & Python E2E) | `1.39 s` | `cargo test -p son-ipc --lib` |
| `SON.Desktop.Tests` Release (89 tests) | `3 s` | `dotnet test -c Release` |

## 2. Resource Safety Mechanisms Built Into V7

1. **Single-Heavy-Model Discipline:** Respects `OLLAMA_MAX_LOADED_MODELS=1`. `include_vision_model` defaults to `false` so routine desktop observation never evicts `qwen3.5:4b` or `mimo-v2.6:latest` or risks OOM alongside `qwen3-vl:8b` (`273 MiB` VRAM headroom).
2. **Non-Blocking Async Runtime:** Synchronous Win32 capture, GDI JPEG resize, COM STA UIA lookup, and WinRT OCR execute inside `tokio::task::spawn_blocking`, keeping Tokio I/O and IPC latency responsive.
3. **Deduplication & Bounded Memory:**
   - Static screens return `ChangeKind::None` and skip OCR/vision invocation entirely.
   - `LatestFrameSlot` holds at most **1** frame in RAM (stale frames dropped immediately and counted via `frames_dropped_stale`).
   - Action history bounded to `100` items; event ring buffer bounded to `200` items.
   - WPF polling runs at `1.2 s` intervals **only** when a live session is active and stops immediately on pause/stop/kill switch/take control.
4. **Adaptive Pressure Throttling:** Automatically caps cadence to `<= 0.67 FPS` (`Elevated`), `<= 0.50 FPS` (`low_resource_mode`), `<= 0.33 FPS` (`High`), and `<= 0.20 FPS` (`Critical`).

## 3. Binary Footprint (Release)

| Artifact | Size (bytes) | SHA-256 | Signing |
|---|---:|---|---|
| `target\release\son-backend.exe` | `36,521,984` | `D20442F5CDE12B9BCEC0D542B4256E8C3015671A2F3C36BA69CD1D45266B9429` | `NotSigned` |
| `SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe` | `284,160` | `FCDAC3278003D068ED21D5DC717B9E8E7D3D0D4678F513A27CB42007F3A666EB` | `NotSigned` |
| `SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.dll` | `1,978,880` | `FDB5701CD636401957FB04CEBA437570232F307309A5DDE4299C4AAB5419C215` | `NotSigned` |
