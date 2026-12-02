# SON V3 — Offline Voice Setup Guide (STT & TTS)

## 1. Current Out-of-the-Box Capabilities

| Capability | Status | Engine & Local Paths |
|---|---|---|
| **Microphone Capture & Playback** | Ready | Native Rust `cpal` WASAPI (`EnergyVad` + barge-in cancellation) |
| **English Neural TTS** | Ready | `C:\Users\piyush\AppData\Roaming\Python\Python313\Scripts\piper.exe` + `C:\AI\en_US-lessac-medium.onnx` (+ `.onnx.json`); Windows SAPI fallback (`Microsoft David Desktop`, `Microsoft Zira Desktop`) |
| **English Offline STT** | Ready | Native Windows `System.Speech.Recognition` (`en-US`, `en-IN`) |
| **Hindi / Hinglish Offline STT** | Provision Required | Refuses cleanly with `SttError::MissingMultilingualModel` until `whisper-cli.exe` + GGML weights are provisioned |
| **Hindi Offline TTS** | Provision Required | Refuses cleanly with `TtsError::UnsupportedVoice` until a `hi-IN` voice is installed |

---

## 2. Provisioning Multilingual Whisper (English + Hindi + Hinglish)

Because offline decoding stays **100% local** with zero Python dependencies:

1. **Obtain Native Binary (`whisper-cli.exe`):**
   - Download an official Windows release binary (`whisper-cli.exe`) from `https://github.com/ggerganov/whisper.cpp/releases` OR build cleanly using the installed VS 18 BuildTools (`cmake` + MSVC).
   - Place `whisper-cli.exe` at `C:\AI\SON\bin\whisper-cli.exe` (auto-discovered) or configure its exact path.

2. **Obtain Multilingual GGML Model Weights:**
   - **Trusted Source:** `https://huggingface.co/ggerganov/whisper.cpp`
   - **Recommended Model (`ggml-medium.bin`):** ~`1.53 GB` disk, ~`2.5 GB` VRAM/RAM (high Hindi + English Hinglish accuracy; fits cleanly inside RTX 4060 `8 GB` VRAM).
   - **Lightweight Alternative (`ggml-small.bin`):** ~`488 MB` disk, ~`1.2 GB` VRAM/RAM.
   - Place the `.bin` file at `C:\AI\SON\models\ggml-medium.bin` (or `C:\Users\<user>\.cache\whisper\ggml-medium.bin`).

3. **Configuration (`config/son.toml` or Environment Variables):**

```toml
[voice]
whisper_cli_path = "C:\\AI\\SON\\bin\\whisper-cli.exe"
whisper_model_path = "C:\\AI\\SON\\models\\ggml-medium.bin"
piper_model_path = "C:\\AI\\en_US-lessac-medium.onnx"
```

Or via environment variables:

```powershell
$env:SON_WHISPER_CLI = "C:\AI\SON\bin\whisper-cli.exe"
$env:SON_WHISPER_MODEL = "C:\AI\SON\models\ggml-medium.bin"
```

---

## 3. Provisioning Hindi TTS (Optional)

- Download a `hi_IN-*.onnx` + `.onnx.json` model (e.g., `hi_IN-rohan-medium.onnx` from Piper voices on HuggingFace `rhasspy/piper-voices`) and point `[voice] piper_model_path` to it, OR install the Windows Hindi Speech Language Pack under Windows Settings -> Time & Language -> Speech.
