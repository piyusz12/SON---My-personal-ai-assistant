# SON V8.2 — Resource Scheduler & GPU Residency Report

**Milestone:** Project Skydive (Real-Time Multimodal Intelligence Prototype)  
**Date:** 2026-12-26  
**Target GPU:** NVIDIA GeForce RTX 4060 Laptop GPU (`8,188 MiB` VRAM total)

## 1. Design Constraints
- Single-heavy-model residency discipline matching `OLLAMA_MAX_LOADED_MODELS=1`.
- Never load two large models simultaneously on 8 GB VRAM.
- Never allow background `Embedding` (`nomic-embed-text:latest`) requests to evict a resident reasoning/vision model.
- Hard `>95%` VRAM ceiling gate (`skip_for_residency=true` when NVML reports `>95%` occupancy for a different workload).
- Report real NVML telemetry (`None` / `"N/A"` when NVML is unavailable — zero fabricated numbers!).

## 2. Implementation (`InferenceScheduler`)
Located in `crates/son-core/src/multimodal_v82.rs`:
- `plan_dispatch(workload, installed_models, vram_used_percent)` returns `ScheduledInferenceDecision { selected_model, unload_before_load, skip_for_residency, reason }`.
- Sequential unload executes via `orch.ollama.unload_model(old_model).await` **before** dispatching the next model.
- Tracks real counters served via `live.multimodal_status`:
  - `active_model`, `active_workload`, `inference_status`
  - `swap_count`, `embedding_evictions_prevented`
  - `vision_calls`, `vision_skipped_unchanged`, `reasoning_calls`
  - `last_latency_ms`, `queue_depth`
  - `dropped_audio_chunks`, `dropped_visual_frames`
  - `vram_used_mib`, `vram_total_mib`, `gpu_util_pct`, `gpu_temp_c`

## 3. Live Measured GPU & Swap Telemetry (Scenario H + A–E)
| Turn / Workload | Model | Swapped? | Vision? | LLM ms | Wall ms | VRAM Used | GPU Temp |
|---|---|---|---|---:|---:|---:|---:|
| Scenario A (cold/swap + VLM) | `qwen3.5:4b` | yes (after `qwen3-vl:8b`) | yes | 8,843.3 | 43,155.4 | 4,569 MiB | 71 °C |
| Scenario E (reasoning + VLM) | `Qwen3:8b` | yes (after `qwen3-vl:8b`) | yes | 11,275.1 | 44,576.0 | 6,256 MiB | 80 °C |
| H1 `warm_light_1` (swap from `Qwen3:8b`) | `qwen3.5:4b` | yes | skipped (`#1`) | 7,386.0 | 10,326.3 | 4,560 MiB | 73 °C |
| H2 `warm_light_2` (warm reuse!) | `qwen3.5:4b` | **no** | skipped (`#2`) | **1,234.9** | **1,271.7** | 4,560 MiB | 74 °C |
| H3 `reasoning_3` (swap from `qwen3.5:4b`) | `Qwen3:8b` | yes | skipped (`#3`) | 9,200.3 | 9,210.0 | 6,256 MiB | 75 °C |

- **Peak VRAM Observed:** `6,256 / 8,188 MiB` (`76.4%` — comfortably below the `95%` ceiling!).
- **Peak GPU Temp Observed:** `80 °C` during sustained VLM + reasoning swap (`98%` peak GPU utilization at end of H3).
- **Cumulative Run Counters (end of Scenario H):** `swap_count = 9`, `vision_calls = 4`, `vision_skipped_unchanged = 3`, `reasoning_calls = 7`, `dropped_visual_frames = 38`, `dropped_audio_chunks = 0`, `queue_depth = 0`.

## 4. Key Engineering Takeaway
Keeping `qwen3.5:4b` warm with event-driven vision gating yields **`1.27 s`** end-to-end latency. Every full VLM <-> LLM bounce adds **`~30–35 s`** on this RTX 4060 Laptop GPU — confirming why event-driven vision gating (`should_trigger_vision_analysis`) and strict embedding non-eviction are essential on 8 GB VRAM.
