# SON V6.0 Known Limitations & Explicit Gaps (`KNOWN_LIMITATIONS`)

This document explicitly distinguishes implemented and locally verified behavior from items requiring external credentials, code-signing certificates, or future OS-level hardening.

1. **Live Third-Party Cloud LLM APIs Not End-to-End Tested in CI**
   - `OpenAI`, `Anthropic`, and `Gemini` Tier-C smoke tests (`son-providers/tests/live_providers.rs`) skipped because `SON_TEST_OPENAI_API_KEY`, `SON_TEST_ANTHROPIC_API_KEY`, and `SON_TEST_GEMINI_API_KEY` are unset in this offline/local workstation environment.
   - Local **Ollama** inference was verified live against `qwen3-vl:8b`.

2. **External OAuth Connectors Tested Against Local Mock HTTP Endpoints**
   - `GitHub`, `Google Calendar`, `Gmail`, `Google Drive`, `Microsoft Graph`, `Slack`, and `Notion` REST clients, 3-tier permission gates, and `_approval_id` approval-hash enforcement were verified against deterministic local `axum` HTTP mock servers and unit tests.
   - Live end-to-end OAuth consent flows against external SaaS tenants require registered per-vendor OAuth client IDs and user consent tokens.

3. **Unsigned Windows Binaries & Installer**
   - `SON-V6.0-Setup-x64.exe`, `SON.Desktop.exe`, and `son-backend.exe` are unsigned local builds (`signtool` / EV Authenticode certificate is not present on this workstation). Microsoft Defender SmartScreen prompts will appear if distributed externally without Authenticode signing.

4. **Operating-System Isolation Boundary**
   - Shell executions, Chromium CDP browser sessions, and stdio MCP servers use Windows `WinJobObject` process-tree containment, active-process/memory quotas, kill-on-close, and DPAPI-backed origin-scoped credential brokering (`IsolationLevel`), rather than hardware hypervisor micro-VMs.

5. **Connector Offline Fallback Display**
   - When `SON.Desktop` renders `ConnectorsView` before IPC connection completes or against legacy user state containing only previously configured entries, `connector.list` surfaces persisted connectors rather than automatically hydrating unconfigured built-in `connector.manifests` until queried/configured.
