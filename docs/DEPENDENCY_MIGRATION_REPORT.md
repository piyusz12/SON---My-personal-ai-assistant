# SON V3 — Dependency Migration Report

All Python runtime packages listed previously in `requirements.txt` have been replaced by static/native Rust crate dependencies in `Cargo.toml`:

| Retired Python Package | Native Rust Replacement |
|---|---|
| `pydantic`, `pydantic-ai` | `serde`, `serde_json`, `son-tools` JSON Schema validator |
| `ollama` | `son-models::OllamaClient` (`reqwest` 0.13 streaming + rustls) |
| `psutil`, `pywin32`, `comtypes`, `pyautogui` | `windows` 0.101, `sysinfo` 0.40, `son-windows` |
| `mss`, `Pillow`, `opencv-python` | Win32 GDI BitBlt + `image` 0.25 (`son-windows` / `son-vision`) |
| `python-docx`, `openpyxl`, `python-pptx` | Pure-Rust OpenXML generator (`zip` 9.9 in `son-windows`) |
| `sqlite3` / `chromadb` (runtime writes) | `rusqlite` 0.43 (`bundled` WAL mode) + `son-memory::VectorStore` |
| `nvidia-ml-py` | `nvml-wrapper` 0.13 (`son-models::GpuManager`) |
| `duckduckgo-search`, `trafilatura`, `requests` | `reqwest` + `scraper` 0.29 + SSRF validator (`son-tools::web`) |
| `mcp` SDK | `rmcp` 3.12 (`stdio`, `streamable_http`, `sse` in `son-mcp`) |
| `sounddevice`, `soundfile`, `webrtcvad` | `cpal` 0.18 WASAPI + `EnergyVad` (`son-voice`) |
| `e2b` Python SDK | `E2BSandboxClient` REST over `reqwest` (`son-execution::e2b`) |
