# SON V3 — Performance & Resource Optimization Report

**Hardware:** Windows 11 x64 | AMD Ryzen 7 7840HS | NVIDIA RTX 4060 Laptop GPU (8 GB VRAM, 95% cap = `7,778.6 MB`) | 16 GB RAM  
**Release Artifact:** `target\release\son-backend.exe` (`22,666,240` bytes) + `SON.Desktop.exe` (`142,848` bytes)

---

## 1. Measured Release & Hardware Benchmarks

| Operation | Measured Latency / Footprint | Notes |
|---|---|---|
| **Cold Backend HTTP Readiness (`S1_READY`)** | `588.68 – 1,225.38 ms` | Full Tokio/Axum/NamedPipe/SQLite/Orchestrator startup |
| **Backend Idle Working Set (RSS)** | `41.05 – 41.25 MB` | `~27.12 – 27.20 MB` Private Bytes (`Process.WorkingSet64`) |
| **CLI Single-Shot `--health` / `--check-config`** | `139.76 ms` / `766.68 ms` | Fast diagnostic probes with zero orphan processes |
| **WPF Cold Launch -> Pipe + HTTP Ready** | `< 1.5 s` (`267.4 ms` telemetry call) | Spawns release `son-backend.exe` cleanly via Job Object |
| **WPF Backend Crash Recovery Time** | `< 1.0 s` | Unexpected exit triggers automatic respawn & handshake |
| **IPC `voice_devices` / `model_list`** | `13.89 ms` / `52.25 ms` | 4 WASAPI audio endpoints; 9 local Ollama models |
| **WinRT `Windows.Media.Ocr` (PNG)** | `23.11 ms` (warm) / `65.97 ms` | Pure local WinRT OCR with boundary sanitization |
| **Local Vision VQA (`qwen3-vl:8b`, `num_ctx=2048`)** | `3,624.74 ms` (warm GPU) | Avoids 36 GB KV allocation via bounded `num_ctx=2048` & `think=false` |
| **Local Vision Probe (`vision_probe` live)** | `11,456.59 ms` | Includes initial CUDA load of `qwen3-vl:8b` (`~6.1 GB`) + OCR check |
| **Piper Neural TTS (`en_US-lessac-medium.onnx`)** | `2,384.42 ms` (`151,596` WAV bytes) | Natural 9-word offline neural synthesis |
| **Offline English STT (`System.Speech` `en-US`/`en-IN`)** | `288.77 ms` / `522.88 ms` (`100 ms` silence) | Deterministic WAV recognition on English queries |
| **Semantic Memory (`nomic-embed-text:latest`)** | `1,887.91 ms` add+embed / `881.29 ms` query | End-to-end L2+L3 persistence & legacy Chroma keyword lookup |
| **Full Rust + WPF Automated Test Run** | `~14 s` Rust (`68` tests) + `4 s` `.NET` (`19` tests) | Zero skipped or ignored tests |

---

## 2. Resource & Reliability Optimizations Implemented

1. **Bounded Vision KV Cache & Automatic Image Downscaling (`crates/son-vision/src/manager.rs`):** Resizes images exceeding `1600px` / `4 MB` (`MAX_VISION_IMAGE_BYTES = 20 MB`) and pins `VISION_NUM_CTX = 2048`, preventing `qwen3-vl:8b` (`262K` default context) from requesting 36 GB KV buffers and crashing OOM on 16 GB RAM / 8 GB VRAM laptops.
2. **Short-Circuit Non-Transient Ollama Errors (`crates/son-models/src/ollama.rs`):** Eliminates 3.5 seconds of wasted exponential retry backoff when Ollama reports deterministic failures (`unknown model architecture`, `out of memory`, `not found`).
3. **RAII GDI / Process Handle Guards (`crates/son-windows/src/{input.rs, window.rs}`):** `ScreenDcGuard`, `MemDcGuard`, `BitmapGuard`, `DesktopGuard`, and `HandleGuard` guarantee zero GDI or Kernel handle leaks even on error exits.
4. **Concurrency & Memory Caps on IPC (`crates/son-ipc`):** `32`-client semaphores across Named Pipe & WebSocket and `10 MiB` body/frame limits across HTTP, WS, and Pipe prevent connection/payload exhaustion.
5. **Single GPU Resident Model Discipline:** `probe_vision_models` and bounded `num_ctx` avoid stacking multiple heavy LLM + Vision models simultaneously above the 95% RTX 4060 VRAM ceiling.
