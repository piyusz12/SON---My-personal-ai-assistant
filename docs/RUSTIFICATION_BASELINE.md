# RUSTIFICATION_BASELINE.md — Measured Pre-Migration Baseline Metrics

**Repository**: `C:\AI\SON`  
**Measured Date**: December 1, 2026  
**Host Hardware**: AMD Ryzen 7 7840HS (8C/16T), NVIDIA RTX 4060 Laptop GPU (8,188 MB VRAM), 16 GB DDR5 RAM, Windows 11 x64

---

## 1. Measured Production Source Code Ownership (Before Migration)

Counts generated programmatically across all tracked/workspace files excluding `.git`, `__pycache__`, `.venv`, `bin`, `obj`, `target`, `.pytest_cache`, `node_modules`, and non-code assets:

| Language | Scope | Production LOC | Test LOC | % of Non-UI Backend Prod LOC (`35,763` LOC) |
|---|---|---:|---:|---:|
| **Python** (`.py`, `.pyi`) | Root modules, `core/`, `services/`, `memory/`, `vision/`, `plugins/`, `tools/`, `agents/`, `native/` | **34,990** | **9,165** | **97.84%** |
| **C / C++** (`.c`, `.cpp`, `.h`) | `native/son_accel.c`, `native_core/`, `native_vision/` | **832** | 0 | **2.33%** |
| **Rust** (`.rs`) | `native_rust/` standalone CLI prototype | **81** | 0 | **0.23%** |
| **C# Non-UI Helper** (`.cs`) | `native_windows/Program.cs` | **86** | 0 | **0.24%** |
| **C# / XAML UI** (`.cs`, `.xaml`) | `SON.Desktop/` (WPF presentation shell) | **5,050 `.cs` + 4,963 `.xaml`** | **596 `.cs`** | *(Presentation UI, excluded from backend %)* |

*(Note: `Python` 34,990 = 34,926 `.py` + 64 `.pyi`; total non-UI backend LOC = `34,990 + 832 + 81 + 86 = 35,989` before removing duplicate `.pyi`.)*

---

## 2. Measured Baseline Test Suite Results

| Test Suite | Command | Passed | Failed / Notes |
|---|---|---:|---|
| **.NET 8 WPF Suite** | `dotnet test SON.sln -c Release --no-restore` | **18 / 18** | 0 failed, 0 skipped (`4s`) |
| **Python Deterministic Suites** | `pytest tests/execution/ tests/gui/ tests/mcp/ tests/test_host_agent.py tests/test_secure_tool_execution.py tests/test_desktop_ipc.py tests/test_gpu_cap.py tests/test_hardware.py tests/test_websocket_server.py tests/test_whatsapp_messaging.py tests/test_office_automation.py` | **249 / 249** | `23.99s` (`tests/execution/`: 63, `tests/gui/`: 45, `tests/mcp/`: 30, etc.) |
| **Python Security & Orchestration** | `pytest tests/test_security_defenses.py tests/test_interface_standardization.py tests/test_mandatory_defensive_agent.py tests/test_unified_orchestration.py tests/test_central_orchestrator.py tests/test_v3_comprehensive.py tests/test_v3_remediation_waves.py tests/verify_whatsapp_pipeline.py` | **173 / 173** | `16.81s` |
| **Python Memory & Embeddings** | `pytest tests/test_gpu_cap.py tests/test_hardware.py tests/test_memory.py tests/test_embedding.py` | **12 / 12** | `38.32s` (cold-loads `nomic-embed-text:latest` into VRAM) |
| **Python Identity / Session / Approval** | `pytest tests/test_identity_session_approval.py -k "not test_concurrent_user_isolation"` | **21 / 21** | `29.62s`; `test_concurrent_user_isolation` (10 concurrent live Ollama turns) stalled >30s under Ollama serialization |

---

## 3. Measured Baseline Micro-Benchmarks

### 3.1 `benchmarks/benchmark_native.py` (`Native Acceleration Active: False`, NumPy OpenBLAS fallback)
- **Fast RMS (VAD, 2,400 float32 samples)**: `1.493 µs/chunk`
- **Fast Audio Resample (1s 48kHz -> 16kHz)**: `0.318 ms/sec`
- **Fast Cosine Similarity (512-dim)**: `3.958 µs/pair`
- **Fast Batch Vector Search (1,000 items × 512)**: `0.571 ms/1k`
- **Fast Audio Normalization (48k samples)**: `0.016 ms/sec`
- **Fast Frame Motion SAD (640×480×3)**: `3.246 ms/frame`

### 3.2 `benchmarks/test_intent.py` (`_son_accel` C extension active)
- **Cold C router lookup (`open github.com`)**: `755.10 µs`
- **Warm C router calls (`set volume to 50`, `hi`, `search google for dogs`)**: `4.70 µs – 10.00 µs`
- **Python regex fallback (`COMPLEX`)**: `46.10 µs`

---

## 4. Local Ollama Runtime Inventory (Verified via `/api/tags`)

Active models on `http://127.0.0.1:11434`:
- `llama3.2:latest` (3.2B, Q4_K_M, completion + tools)
- `qwen2.5-coder:7b` (7.6B, Q4_K_M, completion + tools + insert)
- `llama3.2-vision:latest` (10.7B, Q4_K_M, completion + tools + vision)
- `nomic-embed-text:latest` (137M, F16, 768-d embedding)
- `Qwen3:8b`, `qwen3-vl:8b`, `deepseek-r1:8b`, `llama3.1:latest`, `sendmeaiohyeah/whisper-large-v2:latest`
