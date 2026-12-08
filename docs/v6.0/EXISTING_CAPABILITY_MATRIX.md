# SON V6.0 Existing Capability Matrix (`EXISTING_CAPABILITY_MATRIX.md`)

**Date:** 2026-12-08  
**Branch:** `rustification` (`6205ba6`)  

| V6.0 Capability Area | Classification | Verified Current Implementation | Key V6.0 Missing / Partial Gaps |
|---|---|---|---|
| Conversational Interaction & Streaming | **Implemented** | True HTTP SSE streaming across Ollama/OpenAI/Anthropic/Gemini, Named Pipe polling, WPF cancel | Lacks structured side conversations (`conversation_id`) & cross-chat context |
| Agent Engine Architecture | **Partially Implemented** | Deterministic `IntentRouter` + inline 6-turn ReAct loop in `orchestrator.rs` | No modular Resolver/ContextBuilder/Planner/PolicyMediator/Observer/Verifier/Composer, no clarification gate, no chat verification |
| Structured Plans & DAG Execution | **Implemented** | `son-workflow`: SQLite DAG, toposort, batch concurrency, HMAC approvals, completion verify | Isolated from main chat agent turns; opens global DB rather than profile DB |
| Long-Running Background Runtime | **Partially Implemented** | `son-automation`: scheduler, FS/process/event/condition triggers, DST/catch-up, tray | No persistent SQLite leases/heartbeats, runtime survives only inside active backend process, `tick_once` omits telemetry/workflow counts |
| Multi-Profile & Secret Vault | **Implemented** | `son-profiles` + `DpapiSecretVault`: profile isolation, non-secret export/import | `workflows`/`automations` DB paths not profile-switched; `work_context` not injected |
| Personal & Project Memory | **Partially Implemented** | L1 JSONL + L2 SQLite (`facts`, `preferences`, `episodic`) + L3 exact cosine vector store | Unused `conversation_summaries`; no pinned/excluded/decay/provenance; no Project/Goal memory |
| Goals, Milestones & Projects | **Missing** | None | Needs full `goals`, `milestones`, `projects` storage, Goal-to-Plan conversion, progress & UI views |
| Browser Automation & Safety | **Partially Implemented** | `son-browser`: Chromium CDP, SSRF `Fetch.requestPaused`, prompt-injection wrapping, download scan | No `WinJobObject` on browser process, no persistent profile registry, no Credential Broker |
| Windows Computer Use & Isolation | **Partially Implemented** | `son-windows` + `son-vision`: Tier 1–4 UIA + WinRT OCR + `WinJobObject` (Python) + `E2BSandboxClient` | `WinJobObject` not applied to shell/MCP/browser; no AppContainer/RestrictedToken probe or honest `IsolationLevel` badge |
| Connector Ecosystem | **Partially Implemented** | GitHub & Google Calendar (`oauth.rs` PKCE loopback + `ledger.rs` idempotency) | No `ConnectorProvider` SDK/registry; binary `read_only` lacks 3 scoped tiers; Gmail/Drive/Microsoft/Slack/Notion missing |
| Dynamic Skills & Extensions | **Partially Implemented** | `SkillsManager` (`SKILL.md` prompt injection) + sandboxed Python workers | No dynamic skill proposal -> static analysis -> sandbox test -> approval gate; frontmatter `permissions` unenforced |
| Multimodal & Artifacts | **Partially Implemented** | `son-voice` (WASAPI/Whisper/Piper), `son-vision` (OCR/Ollama vision), `document_worker` extract, OpenXML create | `VisionManager` bypasses `ProviderRouter`; no post-generation artifact verifier; no image-gen control |
| Research & Citations | **Partially Implemented** | `WebClient` DuckDuckGo scrape + HTML extract (`wrap_untrusted_content`) | No multi-source comparison, claim provenance, or structured citation report generator |
| Proactive Monitoring & Reminders | **Partially Implemented** | `son-automation` interval/calendar/condition triggers & notifications | Lacks unified Reminder model + `tick_once` condition feeds |
| Security Policy & Audit | **Implemented** | `SecurityPolicyEngine`, `ApprovalManager` HMAC single-use tickets, hash-linked JSONL audit | Needs connector/action-scoped permission grants & policy enforcement on dynamic skills |
| Desktop UX (WPF .NET 8) | **Implemented (V5.2)** | Obsidian/Porcelain/Dynamic Accents, Shell, Home, Chat, Workflows, Automation, etc. | Needs V6.0 coworker workspaces: `My Work`, `Goals`, `Projects`, `Research`, `Files & Artifacts`, `Approvals`, enhanced `Memory` & `Connectors` |
| Installer & Distribution | **Implemented (Dev)** | Inno Setup `SON_V5.iss`, `package-v5.ps1`, SBOM, SHA-256 sums | Unsigned dev binaries (Authenticode signing pending production cert) |
