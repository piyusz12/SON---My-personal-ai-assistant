# SON V3 — Local Vision, OCR & Camera Setup Guide

## 1. Local Vision LLM Configuration

- **Verified Compatible Local Model:** `qwen3-vl:8b` (`architecture: qwen3vl`, `8.8B`, `6.1 GB` Q4_K_M on Ollama `0.40.19` with RTX 4060 CUDA).
- **Incompatible Legacy Model:** `llama3.2-vision:latest` uses legacy `mllama` architecture and fails with HTTP 500 under modern Ollama `llama-server.exe`. `son-config` now defaults `models.vision_model` to `"qwen3-vl:8b"`, and `VisionManager` automatically falls back away from `mllama` via `OllamaClient::probe_vision_models`.
- **KV Cache / VRAM Guard:** `VisionManager` pins `num_ctx = 2048` and `think = false` and caps oversized images to `1600px` max edge so `qwen3-vl:8b` stays comfortably inside `8 GB` RTX 4060 VRAM (`16 GB` host RAM).

Override if desired in `config/son.toml` or environment:

```toml
[models]
vision_model = "qwen3-vl:8b"
```

```powershell
$env:SON_VISION_MODEL = "qwen3-vl:8b"
```

Verify live vision capability via IPC action `vision_probe` (`{"live": true}`).

---

## 2. Offline OCR (`Windows.Media.Ocr`)

- Requires **zero external downloads or Tesseract** — runs natively via WinRT `Windows::Media::Ocr::OcrEngine` (~`23–66 ms` per frame).
- Trigger explicitly via `"mode": "ocr"` or `"ocr_only": true` in `vision_analyze`. OCR results are never reported as multimodal VLM analysis.

---

## 3. Interactive Screen Capture & Camera Privacy

- **Screen Capture:** Always launch `SON.Desktop.exe` / `son-backend.exe` inside your active, unlocked Windows desktop session (`WinSta0\Default`). Locked screens or headless background services safely return diagnostic errors rather than blank screenshots.
- **Camera Privacy:** Camera capture (`HP True Vision FHD Camera` via DirectShow `ffmpeg`) is **strictly disabled by default**. Use the **Camera: Disabled** button in the **Vision** workspace (or IPC `camera_enable` / `camera_disable`) before single-frame capture; each capture immediately releases the hardware handle.
