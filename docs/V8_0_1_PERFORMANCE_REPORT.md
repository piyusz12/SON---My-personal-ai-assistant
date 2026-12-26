# SON V8.0.1 — Performance, Latency & Hardware Usage Report

**Date:** 2026-12-26  
**Hardware:** AMD Ryzen 7 7840HS (`8C/16T`), NVIDIA GeForce RTX 4060 Laptop GPU (`8,188 MiB` VRAM), Windows 11 Build `26300`  
**Active Local Model:** `Qwen3:8b` (`5.2 GB` / `4.87 GiB`, `num_ctx=4096`, `temperature=0.1`) — zero concurrent large models loaded.

## 1. Direct Streaming Probe (`http://localhost:11434/api/chat`, `prompt_eval_count = 46`)

| Run | Condition | TTFT | Load Duration | Eval Tokens | Eval Duration | Total Time | GPU VRAM Used / Free | GPU Util / Temp |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Baseline Run 1 | Cold load | `6,269.6 ms` | `5,749.3 ms` | `946` | `21,322.8 ms` | `27,376.5 ms` | `6,377 / 1,580 MiB` | `98%` / `74.59°C` |
| Baseline Run 1 | Warm resident | **`109.1 ms`** | `6.7 ms` | `312` | `6,877.3 ms` | `6,941.8 ms` | `6,377 / 1,580 MiB` | `98%` / `76.05°C` |
| AFTER Run 2 | Already resident (`gpu_idle=6,363 MiB`) | `824.6 ms` | `131.6 ms` | `336` | `7,567.0 ms` | `8,339.6 ms` | `6,352 / 1,605 MiB` | `81%` / `68.07°C` |
| AFTER Run 2 | Warm follow-up | `142.8 ms` | `39.0 ms` | `422` | `9,484.0 ms` | `9,583.1 ms` | `6,346 / 1,611 MiB` | `21%` / `75.76°C` |

## 2. Full `project.plan` (`use_llm: true`, `Qwen3:8b`, 45-Tool Prompt)

- **AFTER latency range (11 calls):** `15,088.7 ms` (`REPEAT 02` warm) to `34,658.7 ms` (`10_incomplete_info`).
- **Peak observed VRAM:** `6,385 MiB / 8,188 MiB` (`78.0%`, `1,572 MiB` headroom remaining).
- **Peak observed GPU temperature:** `86.75°C` during sustained back-to-back `98–99%` compute utilization.
- **Unloading behavior:** When `PlanValidator` rejected a plan (`01`/`08` baseline, `08`/`09`/`10` AFTER), GPU VRAM dropped cleanly to `1,322–1,361 MiB` during cooldown between runs.

## 3. Measurement Limitations (Honest Notes)

- **Host RAM telemetry:** `Get-CimInstance Win32_OperatingSystem` was denied inside the sandbox (`Access to a CIM resource was not available to the client`), so host RAM free/total numbers were **not** fabricated and remain recorded from V7 hardware audits (`16 GB` physical baseline).
- **Cold Run 2 note:** `Qwen3:8b` was still cached in Ollama memory from Run 1 at the start of AFTER Run 2 (`load_duration_ms = 131.6 ms`); true cold load time is represented by Baseline Run 1 (`5,749.3 ms`).
- **Multi-hour soak:** Long-duration thermal/VRAM soak under sustained background workflows remains pending.
