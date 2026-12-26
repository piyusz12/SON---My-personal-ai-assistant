# SON V8.3 — Scheduler & Performance Report

**Milestone:** Project Skydive — Prototype Completion & Reliability  
**Date:** 2026-12-26  
**Hardware:** AMD Ryzen 7 7840HS · NVIDIA GeForce RTX 4060 Laptop GPU (`8,188 MiB` VRAM) · Windows 11  
**System RAM (Measured Natively via `son-windows::SystemMonitor`):** `15,654 MB` total (`11,615–12,456 MB` used during E2E runs)

## 1. Scheduling Improvements Implemented
- **DOM / UIA Preference Gate (`should_trigger_vision_analysis_with_sources`):** Prefers CDP browser DOM (`>=120` chars) and rich UI Automation trees (`>=200` chars) over expensive `qwen3-vl:8b` swaps on non-pixel questions; still triggers `qwen3-vl:8b` on `AppChanged`, `DialogAppeared`, layout/image/chart/error cues, or `force_vision: true`.
- **Single-Heavy-Model Residency Retained:** Strictly enforces sequential unload/load under `OLLAMA_MAX_LOADED_MODELS=1` (never loads two heavy models simultaneously; embeddings blocked from evicting resident heavy models; `>95%` VRAM ceiling gate active).
- **Distinct Telemetry:** WPF header strip separates `STAGE`, `ACTIVE MODEL`, `INFERENCE STATUS`, `GPU VRAM` (`MiB`), `GPU UTIL / TEMP` (`% · °C`), `SYSTEM RAM` (`GB`), and `SWAPS / DROPS`. Zero fabricated values (`N/A` shown when NVML/RAM unavailable).
- **Truthful Stages:** Added `Verifying` and `Completed` states to `MultimodalActivityState`.

## 2. Measured Results vs. V8.2 Baseline (Real Hardware, Isolated Debug Backend)
| Operation | V8.2 Measured | V8.3 Measured | Change / Note |
|---|---:|---:|---|
| Scenario F (`"List open windows right now"`) | LLM fallback (failed tool, ~sec+) | **`4.2 ms`** (`fast_path`, verified) | **Orders-of-magnitude faster & deterministic** |
| Workflow A `browser_markdown` planning (`qwen3.5:4b`, VLM skipped) | `43,155–50,906 ms` (VLM+LLM) | **`7,564.6 ms`** (Run 2) / `8,136.0 ms` (Run 1) | **`5.3×–6.7×` faster** (no VLM swap!) |
| Workflow C `document_summary` planning (`qwen3.5:4b`) | N/A | **`6,916.0 ms`** (Run 2) / `6,865.6 ms` (Run 1) | Warm/single-model |
| Workflow B `visual_assist` (`qwen3-vl:8b` → `Qwen3:8b` swap) | `44,576 ms` (V8.2 Scenario E) | **`47,397.6 ms`** (Run 2) / `46,439.7 ms` (Run 1) | Hardware-bound sequential swap |
| Approved `create_file` write (`ExecutionRouter`) | N/A | **`0.7–2.6 ms`** | Native Rust `SafeFilesystem` |
| Independent `read_file` SHA-256 verification | N/A | **`4.7–5.6 ms`** | Native Rust read-back |
| Kill Switch (no browser running) | `0.4 ms` | **`3.2 ms`** (incl. approval revoke) | Atomic cancellation |
| Kill Switch (real headless browser running) | N/A | **`88.5 ms`** | Actually closed CDP browser + revoked approval |
| Peak VRAM observed (Workflow A) | `6,256 / 8,188 MiB` (E) | **`4,608–4,698 / 8,188 MiB`** (A) | `57%` VRAM (`91–92%` GPU util, `66–69 °C`) |

## 3. Remaining Honest Limitations
- Full `qwen3-vl:8b` ↔ `Qwen3:8b` swaps remain **~`46–47 s`** on RTX 4060 8 GB VRAM with `OLLAMA_MAX_LOADED_MODELS=1`.
- Audio transcription remains overlapping-chunk `faster-whisper` (`750 ms / 150 ms` reconciliation), NOT native streaming Whisper encoder decoding; room-mic acoustic latency & AEC were not measured with a live speaker in V8.3.
