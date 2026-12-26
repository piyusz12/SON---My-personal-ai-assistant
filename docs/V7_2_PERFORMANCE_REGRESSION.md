# SON V7.2 — Performance Regression Verification vs V7.1

**Date:** 2026-12-26  
**Hardware:** AMD Ryzen 7 7840HS (`8C/16T`), NVIDIA RTX 4060 Laptop GPU (`8,188 MiB` VRAM, Driver `621.47`, idle `866 MiB` used / `7,091 MiB` free / `46.82°C`), `16 GB` RAM, `\\.\DISPLAY1` (`1920×1080` at `125%` DPI).

## 1. Side-by-Side Comparison

| Metric | V7.1 Baseline (`2026-12-23`) | V7.2 Verified (`2026-12-26`) | Regression? |
|---|---:|---:|---|
| Active Window GDI Capture (`960×1020`) | `24.31 ms` med (`30.45 ms` p95) | Unchanged code path | No regression |
| Active Window WGC One-Shot (`960×1020`) | `217.97 ms` med (`237.74 ms` p95) | Unchanged code path | No regression |
| Desktop GDI Capture (`1280×720`) | `96.87 ms` med (`100.81 ms` p95) | Unchanged code path | No regression |
| Desktop WGC One-Shot (`1280×720`) | `312.40 ms` med (`344.96 ms` p95) | Unchanged code path | No regression |
| Kill Switch — Capture + Ollama Stream | `0.2–0.3 ms` backend (`0.5–0.8 ms` RTT) | **`0.20 ms` backend med (`0.71 ms` RTT med, `0.81 ms` p95)** | **None** |
| Kill Switch — Python `document_worker` | *(not isolated)* | **`17.50 ms` backend med (`18.01 ms` RTT med, `24.55 ms` p95)** | Baseline established |
| Kill Switch — Live Chromium CDP | `74.6–83.3 ms` backend | **`73.40 ms` backend med (`73.79 ms` RTT med, `90.73 ms` p95)** | **Improved slightly** |
| Kill Switch — Live WinRT TTS | `0.9 ms` RTT (1 trial) | **`0.30 ms` backend med (`0.94 ms` RTT med, `1.28 ms` p95)** | **None** |
| Kill Switch — Voice Phrases | `0.2 ms` (`band karo`) | **`0.05 ms` backend med (`2.70 ms` RTT med, `6.27 ms` p95)** | **None** |
| Notepad Isolated Tab Launch → Verify | `typed_ok=False` | **`1,260.5 ms` launch/tab + `572.6 ms` input/verify (`2.36 s` total)** | **Fixed & Verified** |
| Ollama 5-Model Stack (`0.40.25`) | `qwen3.5:4b` `67.34 tok/s`, `Qwen3:8b` `41.46 tok/s`, `qwen3-vl:8b` `28.7 tok/s` | Unchanged | No regression |
| `SON.Desktop` Release Build + Tests | `93/93` (`3–5 s`) | **`93/93` (`2 s`), build `1.20 s`** | **None** |
| `son-backend.exe` Release Size | `36,583,424` B | **`36,583,424` B** | Exact match |
