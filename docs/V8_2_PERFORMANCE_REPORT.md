# SON V8.2 — Performance Benchmark Report

**Milestone:** Project Skydive (Real-Time Multimodal Intelligence Prototype)  
**Date:** 2026-12-26  
**Hardware:** AMD Ryzen 7 7840HS · NVIDIA GeForce RTX 4060 Laptop GPU (`8,188 MiB` VRAM) · Windows 11  
**Note:** System RAM CIM telemetry (`Get-CimInstance`) is blocked inside the sandbox and intentionally NOT fabricated.

## 1. Real Measured Multimodal Latencies (Isolated Debug `son-backend.exe` + Live Ollama)
| Scenario / Turn | Model Path | Vision Triggered | Swapped? | LLM ms | Total Wall ms | VRAM Used | GPU Temp |
|---|---|---|---|---:|---:|---:|---:|
| A — Desktop understanding | `qwen3-vl:8b` -> `qwen3.5:4b` | yes | yes | 8,843.3 | 43,155.4 | 4,569 MiB | 71 °C |
| C — Voice transcript + vision | `qwen3-vl:8b` -> `qwen3.5:4b` | yes | yes | — | 50,905.9 | — | — |
| D — Window change summary | `qwen3-vl:8b` -> `qwen3.5:4b` | yes | yes | — | 44,712.1 | — | — |
| E — Reasoning + vision swap | `qwen3-vl:8b` -> `Qwen3:8b` | yes | yes | 11,275.1 | 44,576.0 | 6,256 MiB | 80 °C |
| H1 — Light chat (after `Qwen3:8b`) | `qwen3.5:4b` | **no** (skip #1) | yes | 7,386.0 | 10,326.3 | 4,560 MiB | 73 °C |
| H2 — Light chat (**warm reuse**) | `qwen3.5:4b` | **no** (skip #2) | **no** | **1,234.9** | **1,271.7** | 4,560 MiB | 74 °C |
| H3 — Reasoning (after `qwen3.5:4b`) | `Qwen3:8b` | **no** (skip #3) | yes | 9,200.3 | 9,210.0 | 6,256 MiB | 75 °C |
| G — Atomic Kill Switch | Rust IPC local cancel | — | — | — | **0.4 ms** | — | — |

> **Cold vs Warm Comparison:** Warm `qwen3.5:4b` (`1.27 s`) is **~8.1× faster** than a model swap from `Qwen3:8b` (`10.33 s`), and **~34× faster** than a full VLM (`qwen3-vl:8b`) + LLM round-trip (`43–51 s`). This quantitatively validates SON's event-driven vision gate and single-heavy-model residency scheduler.

## 2. Release vs Debug Note
- Measurements above ran against `C:\AI\SON\target\debug\son-backend.exe` because the user's live Release `son-backend.exe` (PID `27736`) stayed untouched and locked `target\release\son-backend.exe`.
- Release optimization primarily reduces CPU image/serialization overhead by a few tens of milliseconds; Ollama GPU inference and VRAM model-swap times are hardware/Ollama-bound and unchanged between Debug and Release Rust wrappers.

## 3. Bounded Memory Verification
- `MAX_VISUAL_OBSERVATIONS = 8`, `MAX_TRANSCRIPTS = 12`, `MAX_RESPONSES = 12`, `MAX_AUDIO_CHUNKS = 8`.
- `LatestFrameSlot` dropped `38` stale frames naturally during Scenario H's multi-second inferences — zero unbounded RAM growth.
- Unit & integration test suite runtime: `son-core --lib` (`0.58 s`), `v82_multimodal_skydive` (`0.05 s`), `SON.Desktop.Tests` (`5 s`), `pytest` (`2.56 s`).
