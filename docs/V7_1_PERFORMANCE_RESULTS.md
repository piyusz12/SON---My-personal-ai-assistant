# SON V7.1 — Real Hardware Performance & Ollama GPU Results

**Date:** 2026-12-23  
**Hardware:** AMD Ryzen 7 7840HS (`8C/16T`), NVIDIA GeForce RTX 4060 Laptop GPU (`8,188 MiB` VRAM, Driver `621.47`), `16 GB` RAM, Windows 11 Build `26300`  
**Ollama Version:** `0.40.25` at `http://localhost:11434` (`OLLAMA_MAX_LOADED_MODELS=1` discipline preserved)

## 1. Screen Capture Latency (Post-DPI Fix, `1920×1080` at `125%`)

| Operation | Median | p95 | Min / Max | Avg Payload |
|---|---:|---:|---:|---:|
| `primary_desktop` — GDI `BitBlt` (`1280×720`, 15 samples) | **`96.87 ms`** | `100.81 ms` | `92.78 / 102.47 ms` | `124.2 KB` |
| `primary_desktop` — WGC one-shot (`1280×720`, 15 samples) | `312.40 ms` | `344.96 ms` | `301.65 / 413.25 ms` | `130.2 KB` |
| `active_window` — GDI `BitBlt` (`960×1020`, 10 samples) | **`24.31 ms`** | `30.45 ms` | `23.96 / 30.45 ms` | `173.9 KB` |
| `active_window` — WGC one-shot (`960×1020`, 10 samples) | `217.97 ms` | `237.74 ms` | `210.67 / 237.74 ms` | `173.1 KB` |

## 2. Voice STT (`faster-whisper base`, Offline `local_files_only=True`)

- **Model Load:** `584.2 ms` CPU (`int8`), **`512.1 ms`** CUDA (`int8_float16`).
- **Command Inference Latency (7 commands):**
  - CPU (`int8`): **`394.2 – 816.3 ms`**
  - CUDA (`int8_float16`): **`132.3 – 536.6 ms`** (`"Stop!"`: `132.3 ms`, `"Wait."`: `134.6 ms`, `"Band karo."`: `223.0 ms`, `"Ruko."`: `227.1 ms`)

## 3. Local Ollama 5-Model Stack on RTX 4060 (`0.40.25`)

*Idle GPU baseline before testing:* `912–1,000 MiB` used, `6,957–7,045 MiB` free, `44.93–49.11°C`.

| Role | Model | Ctx | Throughput | Latency / TTFT | GPU VRAM (`nvidia-smi` total) | Loaded Models (`api/ps`) | Result |
|---|---|---:|---:|---:|---:|---:|---|
| General | `qwen3.5:4b` | `4096` | **`67.34 tok/s`** | `10,329 ms` cold load+80 tok | `4,733 MiB` (`91%` util, `65.4°C`) | `1` (`3,135 MB` VRAM) | **PASS** |
| Coding / Tools | `mimo-v2.6:latest` | `4096` | — | `10,259 ms` cold load+tool call | `7,324 MiB` (`98%` util, `66.2°C`) | `1` (evicted `qwen3.5:4b`!) | **PASS** (`get_system_info` tool call) |
| Planner | `Qwen3:8b` | `4096` | **`41.46 tok/s`** | `8,811 ms` cold load+80 tok | `6,427 MiB` (`98%` util, `68.8°C`) | `1` (`5,578 MB` VRAM) | **PASS** |
| Vision | `qwen3-vl:8b` | `4096` | **`28.7 tok/s`** | `3,668.5 ms` warm on `1920×1080` PNG | `5,557 MB` model VRAM | `1` | **PASS** (`"The app shown is SON Assistant, and it has a teal border around it."`) |
| Embeddings | `nomic-embed-text:latest` | — | — | fast | minimal | `1` | **PASS** (`dims: [768, 768]`) |

## 4. Kill Switch Cancellation Latency

- Active adaptive capture + live Ollama stream (3 trials): **`0.2 ms`, `0.2 ms`, `0.3 ms`** backend (`0.5–0.8 ms` Named Pipe RTT).
- Active live headless Chromium CDP teardown: **`74.6 ms`** backend (`75.2 ms` RTT).

## 5. V7.1 Release Binary Footprint (`2026-12-26`)

| Artifact | Size (bytes) | SHA-256 | Signing |
|---|---:|---|---|
| `target\release\son-backend.exe` | `36,583,424` | `901ADC180D22E6EE2D5A31F97896D0ECFEE2F40E8F5E5BCEA7CBC4A525079602` | `NotSigned` |
| `SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe` | `284,160` | `FCDAC3278003D068ED21D5DC717B9E8E7D3D0D4678F513A27CB42007F3A666EB` | `NotSigned` |
| `SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.dll` | `1,997,312` | `AD119CCA1B88796C737AC588A42A5209BCA25EA1AF87D6FC40A9F76EC6050D4B` | `NotSigned` |
