# SON — Sentient Operating Nexus

> **Your Personal AI. Your Digital Intelligence. Your Control.**

SON is a local-first Windows 11 AI coworker and desktop automation platform engineered as a **polyglot system** across **Rust**, **C# / .NET 8 (WPF)**, and isolated **Python** AI/document workers:

- **Rust (Authoritative Core & Runtime — `22` workspace members):** Orchestration, goal/plan execution, durable DAG workflows, security policy & HMAC approvals, DPAPI secret vault, multi-profile isolation, multi-provider routing & streaming, persistent SQLite + vector memory, Chromium CDP browser control, Windows UI Automation, trilingual voice pipelines, and Python worker supervision.
- **C# / .NET 8 WPF (`SON.Desktop`):** Native Windows 11 desktop workspace (`25` views + `MainWindow` + transparent Win11 DWM Acrylic/Liquid-Glass `MiniCompanionWindow`), **SON Obsidian** dark and **SON Porcelain** light themes with live dynamic accent presets and contrast checks, communicating strictly over length-prefixed Authenticated Named Pipe IPC.
- **Python (`python/`):** Process-isolated extension runtime (`son-python-runtime` + stdlib-first worker protocol over dedicated IPC pipes) for optional AI/ML and Office/PDF extraction without polluting the Rust security boundary or requiring Python for core operation.

---

## Architecture Overview

```text
+-------------------------------------------------------------------+
|                   SON Desktop (.NET 8 / WPF)                      |
|  MainWindow (Obsidian/Porcelain Themes) + MiniCompanionWindow     |
|  (Win11 DWM Acrylic Glass)                                        |
+---------------------------------+---------------------------------+
                                  |
             Length-Prefixed Authenticated Named Pipe IPC
             (Optional Loopback WebSocket / HTTP API)
                                  |
                                  v
+-------------------------------------------------------------------+
|                 SON Rust Core (son-backend.exe)                   |
|  HostAgent | IntentRouter | AgentEngine | PolicyEngine & HMAC     |
|  ProviderRouter | ProfileManager | MemoryManager | ResourceGov    |
+--------+-----------------+------------------+---------------------+
         |                 |                  |
         v                 v                  v
  Local & Cloud AI    Windows & Browser   Isolated Python Host
  - Ollama (4096 ctx) - UIA / Input/Power - document_worker
  - OpenAI / Anthropic- Trilingual Voice  - ai_ml_worker
  - Google Gemini     - Chromium CDP      - template_worker
  - OpenAI-Compat     - OAuth Connectors
```

### Architectural Principles
1. **Rust is the single security and execution authority:** Neither WPF nor Python workers can bypass `PolicyEngine` risk tiers, single-use argument-bound HMAC approvals, or `DpapiSecretVault`.
2. **Local-first with explicit privacy gates:** `LocalOnly` mode guarantees zero outbound network inference; cloud providers require explicit user opt-in, privacy previews, PII redaction controls, and DPAPI-encrypted BYOK credentials.
3. **Graceful degradation:** Base Rust + WPF operation runs cleanly even when optional Python workers or cloud APIs are absent.
4. **Hardware-safe local inference:** Targeted at Windows 11 x64 (`8 GB` VRAM / `16 GB` RAM baseline) with hard `95%` GPU compute/VRAM safety ceilings, `4096`-token default inference context, and single-heavy-model residency discipline (`OLLAMA_MAX_LOADED_MODELS=1`).

---

## Local Ollama 5-Model Stack

SON routes workloads automatically by `TaskRole` / `ModelTaskKind` across five specialized local Ollama models (`http://localhost:11434`):

| Workload Role | Config Key / `TaskRole` | Default Model | Notes & Hardware Tuning |
|---|---|---|---|
| General conversation | `main_model` / `DefaultChat` | `qwen3.5:4b` | Fast everyday chat (`T=0.7`, `num_ctx=4096`, `think=false` for instant streaming) |
| Coding & agent tasks | `coding_model` / `Coding` | `mimo-v2.6` (`mimo-v2.6:latest`) | Rust/code tasks & tool calls in Developer mode (`T=0.2`, `num_ctx=4096`) |
| Workflow planning & reasoning | `planner_model` / `Planning` | `Qwen3:8b` | Complex reasoning & structured DAG workflow generation (`T=0.1–0.2`, `num_ctx=4096`) |
| Vision & screenshot analysis | `vision_model` / `Vision` | `qwen3-vl:8b` | Visual UI grounding, desktop screenshots & OCR assist (`T=0.1`, `88%` GPU / `12%` CPU offload supported) |
| Embeddings & semantic RAG | `embed_model` / `Embedding` | `nomic-embed-text:latest` | 768-dimension local vector embeddings with LRU + inflight coalescing |

- **Automatic non-destructive legacy migration:** Existing configurations or profile catalogs referencing deprecated defaults (`llama3.2:latest` / `qwen2.5-coder:7b`) migrate automatically on load (`son-config`, `son-providers`, and `SettingsViewModel`) to `qwen3.5:4b` / `mimo-v2.6`, while preserving any custom user-chosen model and all SQLite databases.
- **No fabricated models or silent cloud fallbacks:** `model_set` validates requested tags against Ollama `/api/tags` when reachable (handling implicit `:latest` matching via `model_tag_matches`).

---

## Key Capabilities

### 1. Personalized Multi-Profile Coworker (`son-profiles`, `son-core`)
- Independent local assistant profiles (`prof_default`, custom profiles) with customizable **assistant name, aliases, avatar, greeting, personality presets, communication style, and preferred language**.
- Five-layer prompt assembly isolating platform policies and security boundaries from user identity, conversation context, memory, and untrusted external content.
- Multi-step `AgentEngine` (`IntentRouter` → `ContextBuilder` → `Planner` → `PolicyMediator` → `ToolOrchestrator` → `Observer` → `Verifier` → `RecoveryManager`) with iteration/token/time/monetary loop guards.

### 2. Multi-Provider AI & OAuth Connectors (`son-providers`, `son-connectors`)
- Unified `AIProvider` abstraction supporting **Ollama**, **OpenAI-compatible local runtimes**, **OpenAI**, **Anthropic**, **Google Gemini**, and **custom OpenAI-compatible endpoints** with genuine incremental SSE token/tool-call streaming.
- Loopback PKCE OAuth (`oauth.rs`) with DPAPI token storage, automatic refresh/rotation, revocation, and external connectors (**GitHub**, **Google Calendar**, plus trust-tiered V6 connectors).

### 3. Trilingual Voice & Full PC Automation (`son-voice`, `son-windows`, `son-automation`)
- **English, Hindi (Devanagari), and Hinglish** voice interaction, natural speech cleaning/transliteration (`speech_ext.rs`), Whisper STT, Windows WinRT / Piper TTS, barge-in interruption, and natural intent detection across typed/spoken Hindi/Hinglish/English commands.
- **Windows control & computer use (`son-windows`, `son-vision`, `son-browser`):** Safe app discovery & launch, volume/media/brightness/power controls, COM STA UI Automation (`son-uia-sta`), keyboard/mouse input safety bounds, screenshot delta verification, WinRT OCR, OpenXML `.docx`/`.xlsx`/`.pptx` generation, and isolated Chromium CDP browser sessions with SSRF and prompt-injection defenses.
- **Background automation (`son-automation`, `son-workflow`):** Durable SQLite-backed workflow recovery, DST-aware cron/interval schedules, filesystem watchers (`notify`), process monitors, and tray background continuity.

### 4. Windows 11 Desktop UI (`SON.Desktop`)
- **Obsidian Dark** (`#0B1020`) and **Porcelain Light** (`#F5F7FB`) design token systems with runtime hot-swapping, curated + custom dynamic accents, font scaling, and reduced-motion accessibility.
- **Apple-style Liquid Glass Mini Companion (`MiniCompanionWindow`):** Win11 DWM Acrylic/blur-behind frosted mini overlay for quick chat, voice, and screen actions without cluttering the desktop.
- Dedicated workspaces across `Home`, `Chat`, `Voice`, `MyWork`, `Tasks`, `Workflows`, `Automation`, `Goals & Projects`, `Memory`, `Files`, `Code`, `Browser Sessions`, `Computer Use`, `Vision`, `Models`, `Providers`, `Connectors`, `Skills`, `Assistant Identity`, `Privacy & Permissions`, `Security`, `Activity & Audit`, `System Health`, `Settings`, and `Onboarding`.

### 5. Self-Healing Runtime, Observability & Security (`son-runtime`, `son-telemetry`, `son-security`)
- `AdaptiveResourceGovernor` (`Auto`, `Balanced`, `Performance`, `BatterySaver`) adapting concurrency and polling cadence to CPU, RAM, GPU VRAM, and battery state.
- 19-component liveness/readiness/capability `HealthMonitor`, circuit breakers (`Closed` / `Open` / `HalfOpen`), bounded worker restarts, secret-redacted diagnostic ring buffer, and user-confirmed ZIP support bundles.
- Strict zero-unsafe-Rust policy (`unsafe_code = "forbid"`), Clippy warning prohibition (`unwrap_used`, `expect_used`, `panic` linted), atomic approval tokens bound to canonical JSON argument hashes, and Windows Job Object sandboxing for child processes.

---

## Repository Structure

| Path | Description |
|---|---|
| [apps/son-backend/](apps/son-backend/src/main.rs) | Authoritative Rust runtime binary (`son-backend.exe`) & CLI (`--health`, `--check-config`, `--cli`, `--prompt`, `--json-logs`) |
| `crates/son-config/` | Strongly-typed config loader (`config/son.toml`, `data/app_settings.json`, env overrides, legacy model migration, plaintext secret rejection) |
| `crates/son-core/` | `SonOrchestrator`, `HostAgent`, `AgentEngine`, `IntentRouter`, `V5PlatformController`, skills manager |
| `crates/son-models/` | `OllamaClient`, LRU/coalesced embedding cache, `GpuManager` (NVML), `ModelResourceManager` |
| `crates/son-providers/` | Unified `AIProvider` trait, SSE streaming adapters, `ProviderRouter`, budgets & circuit breakers |
| `crates/son-profiles/` | Multi-profile store, identity/personality customization, 5-layer `PromptBuilder`, V4.6 -> V5 migration |
| `crates/son-workflow/` | Local `WorkflowPlanner`, DAG validator, state machine, durable execution & crash recovery |
| `crates/son-automation/` | Recurring scheduler, event/filesystem/process triggers, autonomy & delivery rules |
| `crates/son-memory/` | 3-layer memory (conversation/episodic, structured SQLite WAL, vector semantic memory), projects & goals |
| `crates/son-security/` | `PolicyEngine`, risk classification, HMAC approvals, input/HTML/tag sanitization, audit logger |
| `crates/son-windows/` | `DpapiSecretVault`, Job Objects, WinRT OCR, UIA, safe filesystem/OpenXML, audio, power, process/app discovery |
| `crates/son-browser/` | Chromium CDP isolation, cookie/credential broker, SSRF & domain policy guards |
| `crates/son-execution/` | Hybrid execution router & optional isolated sandbox runner |
| `crates/son-tools/` | `DefensiveToolRegistry` with JSON schemas & skill bindings |
| `crates/son-connectors/` | External OAuth PKCE & trust-gated service connectors (GitHub, Google Calendar, etc.) |
| `crates/son-mcp/` | Local/external MCP server lifecycle & sanitized environment management |
| `crates/son-voice/` | Audio devices, VAD, Whisper STT, WinRT/Piper TTS, Hindi/Hinglish/English speech extensions |
| `crates/son-vision/` | Screen capture, bounding-box coordinate mapper, webcam privacy gate, pixel-diff verifier |
| `crates/son-python-runtime/` | Managed Python interpreter discovery, manifest validator, process & protocol supervisor |
| `crates/son-runtime/` | `RuntimeSupervisor`, `AdaptiveResourceGovernor`, `EventBus`, lease store, circuit breakers, health |
| `crates/son-telemetry/` | Redacted structured logging, rolling metrics, diagnostic export |
| `crates/son-ipc/` | Length-prefixed Named Pipe server, loopback WebSocket & HTTP API, protocol dispatcher |
| `SON.Desktop/` | .NET 8 WPF desktop application (Views, ViewModels, Services, Themes, Controls) |
| `SON.Desktop.Tests/` | xUnit UI, IPC, theming, coworker & migration tests (`87` tests) |
| `python/` | Optional isolated Python workers (`ai_ml_worker`, `document_worker`, `template_worker`, `common` SDK) |
| `tests/` | Workspace end-to-end integration tests (`e2e`, `gui`, `ipc`, `mcp`, `memory`, `recovery`, `security`, `vision`, `voice`, `windows`) |
| `scripts/` & `installer/` | Inno Setup scripts (`SON.iss`, `SON_V5.iss`, `SON_V6.iss`) and release/backup PowerShell tooling |
| `docs/` | Detailed architecture, security, QA, and release documentation ([docs/INDEX.md](docs/INDEX.md)) |

---

## Prerequisites & Setup

### System Requirements
- **OS:** Windows 11 x64 (Windows 10+ supported for core features; Win11 DWM Acrylic glass recommended)
- **Hardware Baseline:** Multi-core x64 CPU (e.g. Ryzen 7 7840HS), `16 GB` RAM, NVIDIA GPU with `8 GB` VRAM (`RTX 4060` reference) for full GPU inference
- **Toolchains:**
  - Rust stable (`cargo`, `rustc`) + Visual Studio Build Tools C++ (`cl.exe` via `vcvars64.bat`)
  - `.NET 8 SDK` (`dotnet`)
  - [Ollama](https://ollama.com/) (`>= 0.40`) listening on `http://localhost:11434`
  - *(Optional)* Python `>= 3.12,<3.15` for `python/` extension workers

### Pull the Local Ollama Models
```powershell
$env:OLLAMA_HOST = "localhost:11434"
ollama pull qwen3.5:4b
ollama pull mimo-v2.6
ollama pull Qwen3:8b
ollama pull qwen3-vl:8b
ollama pull nomic-embed-text:latest
```

---

## Build & Run

```powershell
# 1. Build native Rust release backend (produces target\release\son-backend.exe)
cargo build --workspace --release

# 2. Launch SON Desktop UI (automatically spawns & connects to son-backend.exe via Named Pipe IPC)
.\SON.bat
```

Direct backend CLI utilities:
```powershell
# Validate config, env overrides, and legacy model migrations
.\target\release\son-backend.exe --check-config

# Run subsystem health & Ollama model discovery probe
.\target\release\son-backend.exe --health

# Start interactive terminal mode
.\target\release\son-backend.exe --cli
```

---

## Verification & Quality Checks

```powershell
# Rust formatting & strict lints
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings

# Full Rust workspace suite (serialized to respect single-model 8 GB VRAM constraints)
cargo test --workspace -- --test-threads=1

# .NET 8 WPF unit & UI test suite
dotnet test SON.Desktop.Tests\SON.Desktop.Tests.csproj -c Debug --no-restore

# Optional Python worker lint & tests
Push-Location python
.\.venv\Scripts\ruff.exe check .
.\.venv\Scripts\python.exe -m pytest -q
Pop-Location
```

---

## Further Documentation
- Complete documentation index: [docs/INDEX.md](docs/INDEX.md)
- Latest QA & security validation reports: [docs/qa/FINAL_QA_REPORT.md](docs/qa/FINAL_QA_REPORT.md), [docs/qa/SECURITY_TEST_RESULTS.md](docs/qa/SECURITY_TEST_RESULTS.md), [docs/qa/BUG_REGISTER.md](docs/qa/BUG_REGISTER.md)
- License: [LICENSE](LICENSE)
