# SON V8.1 — Performance, Thermal & Model-Swap Investigation

## 1. Hardware & Runtime Context
- **CPU:** AMD Ryzen 7 7840HS (`8C/16T`)
- **GPU:** NVIDIA RTX 4060 Laptop GPU (`8,188 MiB` VRAM, driver/KMD `621.47`, CUDA UMD `13.5`)
- **OS:** Windows 11 Build `26300`
- **Local runtime:** Ollama at `http://localhost:11434` (`OLLAMA_MAX_LOADED_MODELS=1`, `num_ctx=4096`)
- **No firmware, BIOS, voltage, driver, or thermal-limit modifications were made.**
- **RAM note:** `Get-CimInstance Win32_OperatingSystem` was denied inside the sandbox environment; no RAM metrics are fabricated here.

## 2. Sustained GPU Thermal, Power, Clock & VRAM Telemetry
Measured with `nvidia-smi` across idle before -> 2 direct `Qwen3:8b` stream probes -> 30 sequential `project.plan` calls (~9 min total) -> idle after (3 s cooldown):

| Metric | Measured Value |
|---|---:|
| Idle temp (before) | `43.8°C` (`3.12 W`, `210 MHz` core / `405 MHz` mem, `920 MiB` VRAM) |
| Peak temp (sustained) | **`86.43°C`** (`pm_01`) |
| Average temp across samples | `76.79°C` |
| Peak board power | **`99.98 W`** (`doc_03`) |
| Peak VRAM used | **`6,372 / 8,188 MiB`** (`77.8%`, well below 95% ceiling) |
| GPU core clock under load | `2,565–2,595 MHz` (max `2,595 MHz`, min idle `210 MHz`) |
| GPU memory clock under load | `8,001 MHz` |
| Idle after (3 s cooldown) | `65.0°C` (`19.24 W`, `2,250 MHz` core, `1,330 MiB` VRAM, `0%` util) |
| Distinct `clocks_event_reasons.active` | `0x0000000000000001`, `0x0000000000000400`, `0x0000000000000404` |

### Exact `nvidia-smi -q -d PERFORMANCE` Counters
Captured immediately after the 30-task evaluation (cumulative device counters):
- `SW Power Capping`: `3,457,374,194 us`
- `SW Thermal Slowdown`: `3,475,579,661 us`
- `HW Thermal Slowdown`: `5,911,869 us`
- `HW Power Braking`: `5,323 us`
- `Sync Boost`: `0 us`
- Current idle state: `P8`, `Idle: Active`, all cap/slowdown flags `Not Active`.

### Assessment of the `86°C` Peak (Matches V8.0.1 `86.75°C`)
- Driving the laptop RTX 4060 at `97–99%` utilization and `88.4–99.98 W` continuously for ~9 minutes heats the chassis smoothly to `86.43°C` with only a `30 MHz` (`-1.15%`) clock dip (`2,595 -> 2,565 MHz`).
- This reflects normal laptop GPU sustained-boost thermal equilibrium near its power/thermal envelope — **not** an acute runaway fault or VRAM overflow.

## 3. Smoking-Gun Latency Finding: Model-Swap Thrashing (`6,352 MiB` <-> `1,330 MiB`)
Every single failed planning task (`git_03`, `doc_02`, `pm_02`, `sec_01`, `sec_02`) and `gpu_idle_after` showed VRAM dropping from **`6,352 MiB`** (`Qwen3:8b`) to **`1,330 MiB`** (`nomic-embed-text:latest`).

Root cause confirmed directly in [`crates/son-workflow/src/memory_bridge.rs`](file:///C:/AI/SON/crates/son-workflow/src/memory_bridge.rs):
1. `retrieve_planning_context` (lines `97–113`) calls `self.ollama.embed(&self.embed_model, ...)` **right before** `WorkflowPlanner::generate_plan`.
2. `record_failed_workflow` -> `store_distilled_fact` (lines `160–196`) calls `self.ollama.embed(&self.embed_model, ...)` **right after** a validation/policy error.
3. Because `OLLAMA_MAX_LOADED_MODELS=1` protects the 8 GB VRAM ceiling, each embedding call **evicts `Qwen3:8b`**, loads `nomic-embed-text:latest`, and forces a **`~5 s` reload of `Qwen3:8b`** on the next planning call (turning a `~6.5 s` warm plan into `~12–17 s`, and turning 2-pass `doc_02` into **`54.7 s`**).

### Recommended V8.2 Optimization (Not Altered in V8.1)
- Avoid calling Ollama embeddings during `retrieve_planning_context` / `record_failed_workflow` when a large chat/planner model is resident in VRAM (or use cached/CPU embeddings / deferred background embedding flush). Expected benefit: ~`5 s` saved per planning call and far lower repeated load/thermal churn.

## 4. Latency Breakdown
- Cold `Qwen3:8b` streaming probe: TTFT `5,379.9 ms`, total `9,589.5 ms` (`5,045.1 ms` load).
- Warm `Qwen3:8b` streaming probe: TTFT `91.0 ms`, total `6,539.6 ms` (`5.2 ms` load).
- Accepted 1-step `project.plan`: `11,952.8–19,743.7 ms`.
- Accepted 2-step `project.plan`: `14,677.4–17,504.9 ms`.
- Accepted 3-step `project.plan`: `19,515.6–23,275.9 ms`.
- Exhausted 1-repair `project.plan` (`doc_02`): `54,717.8 ms`.
