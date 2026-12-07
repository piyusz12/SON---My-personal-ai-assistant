# SON V5.0 — Product Transformation Audit (Phase 0)

**Repository:** `C:\AI\SON`  
**Git Branch / Base Commit:** `rustification` @ `e4d12f2` (`205` preserved working-tree entries; no destructive Git commands run)  
**Audit Scope:** All 19 Rust crates (`apps/son-backend` + `crates/*`), `python/` V4.7 extension runtime, `SON.Desktop` + `SON.Desktop.Tests`, IPC contracts, config/DB layouts, and Inno Setup packaging.

---

## 1. Current Verified Architecture Baseline
- **Rust Backend (`Cargo.toml` v3.0.0):** Complete native core across `son-core`, `son-runtime`, `son-config`, `son-security`, `son-tools`, `son-execution`, `son-windows`, `son-memory`, `son-models`, `son-workflow`, `son-automation`, `son-browser`, `son-voice`, `son-vision`, `son-mcp`, `son-ipc`, `son-telemetry`, plus the **implemented V4.7 Polyglot Python Worker Runtime** (`crates/son-python-runtime/` + `crates/son-windows/src/job_object.rs` + `python/workers/{common,document_worker,ai_ml_worker,template_worker}` synced with `uv` `0.11.2` / CPython `3.14.3`).
- **Desktop (`SON.Desktop`):** `.NET 8` WPF MVVM shell with Obsidian Dark & Porcelain Light design system, 4-slot pooled `NamedPipeIpcClient`, `BackendProcessManager`, and V4.7 Python Extensions panel (`ModelsView`).
- **Installer Tooling:** Inno Setup 6 (`ISCC.exe`) present at `C:\Users\piyush\AppData\Local\Programs\Inno Setup 6\ISCC.exe`. Live SON processes: none running during audit.

---

## 2. Hardcoded Identity, Model & Single-User Assumptions Identified

| Location | Hardcoded / Developer-Specific Assumption | V5.0 Transformation Requirement |
|---|---|---|
| [orchestrator.rs](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs#L79-L81) | `SON_PERSONA_PROMPT` hardcodes `"You are SON ... created by your Father (Dad)"` and fixed hardware prose. | Replace with layered `PromptBuilder` assembling Platform -> Security -> Profile Identity/Personality/Style -> Context -> Untrusted data. |
| [identity.rs](file:///C:/AI/SON/crates/son-security/src/identity.rs#L84-L105) | `usr_primary` hardcodes `display_name: "Dad"` with `"father"`/`"dad"` aliases; single desktop owner assumption. | Support multiple immutable local profiles (`profile_id`), mapping active profile owner cleanly while preserving `"Dad"`/`"SON"` in migrated default profile. |
| [main.rs](file:///C:/AI/SON/apps/son-backend/src/main.rs#L144) | Interactive CLI hardcodes `print!("Dad> ")` and `"usr_primary"`. | Display active profile owner / assistant name dynamically while keeping `--profile` support. |
| [son-config/src/lib.rs](file:///C:/AI/SON/crates/son-config/src/lib.rs#L280-L285) | `ModelsConfig` assumes single local `ollama_host` (`11434`) and fixed defaults (`llama3.2:latest`, `qwen2.5-coder:7b`, `qwen3-vl:8b`, `nomic-embed-text`). | Support arbitrary local/cloud `AIProvider` configs and per-task routing; do not require Ollama for cloud users or cloud for local users. |
| [son-models/src/lib.rs](file:///C:/AI/SON/crates/son-models/src/lib.rs) | Only `OllamaClient` + NVML `ModelResourceManager`; zero generic provider trait, OpenAI/Anthropic/Gemini adapters, or usage/cost ledger. | Add `son-providers` (`AIProvider`, OpenAI/Anthropic/Gemini/OpenAI-compatible/Ollama, DPAPI secrets, privacy gate, token/budget tracker). |
| [son-memory/src/structured.rs](file:///C:/AI/SON/crates/son-memory/src/structured.rs) | Single global `memory/son_structured.db` & `son_vectors.db`; missing user fact editing/category-clear/explanation/enable controls. | Isolate databases cleanly per `profiles/{profile_id}/memory/` and add edit/clear/export/enable APIs. |
| [SonPaths.cs](file:///C:/AI/SON/SON.Desktop/Services/SonPaths.cs) & WPF ViewModels | `ChatViewModel`, `MiniCompanionViewModel`, `SettingsViewModel` default to `llama3.2:latest`; `SecurityViewModel` hardcodes `"APPROVED by Dad"`; `MainWindowViewModel` says `"SON Desktop"`. | Hydrate title, avatar, greeting, approver label, provider badge, and modes dynamically from active profile + IPC; add First-Run Onboarding + V5 workspaces. |
| External APIs & Credentials | No Windows DPAPI encrypted secret storage (`CryptProtectData`); no external OAuth PKCE / REST connectors framework. | Add `crates/son-windows/src/dpapi.rs` and `crates/son-connectors` (GitHub + Google Calendar OAuth PKCE/API Key) gated by `PolicyEngine`. |

---

## 3. Migration Risks & Compatibility Requirements
1. **Preserve V4.6 User Data (`Phase 16`):** Existing `%LOCALAPPDATA%\SON\{config,data,memory,skills}` must migrate non-destructively into `profiles/prof_default/` with automatic pre-migration backup (`global/backups/`) and structured report — never wiping user memory, workflows, or routines.
2. **Preserve V3 Release Artifacts:** Never modify `dist\SON-V3-*`; stage V5 releases into `dist\SON-V5-Release\`, `SON-V5-Portable-x64.zip`, and `SON-V5-Setup-x64.exe`.
3. **Zero Regressions Across Existing Security/Workflow/Python Systems:** Reuse `DefensiveToolRegistry`, `SecurityPolicyEngine`, `ApprovalManager`, `WorkflowEngine`, `AutomationEngine`, and `son-python-runtime` as single sources of truth.

---

## 4. Recommended Implementation Order
1. **Win32 DPAPI Vault + Profile/Identity/Migration Foundation** (`son-windows::dpapi`, `son-profiles`, per-profile `son-memory` isolation).
2. **Multi-Provider AI Platform** (`son-providers`: `AIProvider`, Ollama/Local/OpenAI/Anthropic/Gemini/Generic adapters, task router, privacy gate, DPAPI BYOK, usage & cost ledger).
3. **External Service Connectors & Modes** (`son-connectors`: OAuth2 PKCE + GitHub + Google Calendar, registered into `DefensiveToolRegistry`).
4. **Core & IPC Orchestration** (`son-core`, `son-ipc`, `apps/son-backend` startup migration, layered prompt injection, provider/profile/connector/privacy IPC).
5. **WPF Desktop Redesign & Onboarding** (`SON.Desktop`: Onboarding Wizard, Home, Chat mode/privacy UX, Identity, Providers, Connectors, Privacy & Permissions, Skills, Memory edits).
6. **Packaging, Security Audit, Docs & Full Verification**.
