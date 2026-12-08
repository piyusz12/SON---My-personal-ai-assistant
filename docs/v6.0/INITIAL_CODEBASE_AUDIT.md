# SON V6.0 Initial Codebase Audit (`INITIAL_CODEBASE_AUDIT.md`)

**Date:** 2026-12-08  
**Repository:** `C:\AI\SON`  
**Git Branch:** `rustification`  
**Base Commit:** `6205ba6` (`feat(v5.2): redesign WPF desktop with Obsidian/Porcelain themes, dynamic accents, control library & visual QA`)  
**Protected Untracked User Files:** `docs/v5.2/COWORKER_CAPABILITY_GAP_REGISTER.md` (`0 bytes`), `docs/v5.2/COWORKER_UX_ARCHITECTURE.md` (`0 bytes`)  
**Preserved Release Artifacts:** `dist/SON-V3-*`, `dist/SON-V5-*`, `dist/SON-V5.1-*`  

---

## 1. Phase Zero Verified Build & Test Baseline

| Layer | Command | Outcome | Observed Metrics |
|---|---|---|---|
| **Rust Lint & Build** | `cargo clippy --workspace --all-targets -- -D warnings` | **PASS** (`exit 0`) | `12.27 s`, `21` workspace crates + `apps/son-backend` |
| **Rust Test Suite** | `cargo test --workspace -j 2 -- --test-threads=1` | **PASS** (`exit 0`) | `67` test targets, `137` passed, `0` failed |
| **.NET 8 WPF Suite** | `dotnet test SON.Desktop.Tests\SON.Desktop.Tests.csproj -c Release` | **PASS** (`exit 0`) | `75` passed, `0` failed, `0` skipped (`2 s`) |
| **Python Runtime** | `uv run ruff check . && uv run pytest -q` | **PASS** (`exit 0`) | `ruff` clean, `8` pytest tests passed (`1.60 s`) |

---

## 2. Architecture & Crate-by-Crate Findings

### 2.1 Core Orchestration (`crates/son-core`)
- **What Exists:** `HostAgent` (`host_agent.rs`), `IntentRouter` (`intent_router.rs`), `ThinkingTracker` (`planner.rs`, plus an unused `ExecutionPlan` struct), `V5PlatformController` (`v5_platform.rs`), `SkillsManager` (`skills.rs`), and `SonOrchestrator` (`orchestrator.rs`).
- **Key Gaps vs V6.0 Frontier Agent Platform:**
  1. `process_request_with_stream` (~730 lines inside `orchestrator.rs`) runs a monolithic ReAct loop without modular separation into Intent Resolver, Context Builder, Planner, Policy Mediator, Tool Orchestrator, Observer, Outcome Verifier, Recovery Manager, or Response Composer.
  2. No clarification/ambiguity detection before executing irreversible or ambiguous actions.
  3. Chat turn loop enforces only `max_tool_turns.clamp(1, 6)` with no overall wall-clock deadline, token/cost cap inside agent loop tracking, or post-execution verification (`CompletionCondition` exists only in `son-workflow`).
  4. `WorkflowEngine` (`son_workflows.db`) and `AutomationEngine` (`son_automations.db`) open under global `config.paths.memory_dir` rather than profile-scoped `layout.workflows_dir` / `layout.routines_dir`.
  5. `req.conversation_id` is passed into `SecurityContext` and ignored inside `process_request_with_stream`, collapsing side conversations into one `history.jsonl` buffer.

### 2.2 Durable Workflow & Automation Runtimes (`son-workflow`, `son-automation`, `son-runtime`)
- **What Exists:** Transactional SQLite WAL DAG engine (`WorkflowEngine` with topological sort, batch parallelism, HMAC cross-boot expiry, crash recovery, and `CompletionCondition` verification) + `AutomationEngine` (`Manual`, `OneTime`, `Interval`, `Calendar`, `Filesystem`, `Process`, `InternalEvent`, `Condition` triggers with IANA/DST scheduling and bounded catch-up).
- **Key Gaps:**
  1. `SupervisionRegistry` heartbeats and runtime stage trackers live strictly in RAM (`RwLock`/`Mutex`) with no SQLite lease table or cross-restart task lease ownership.
  2. Closing the WPF window stops host backend when spawned by desktop unless tray mode stays running; no clear runtime survival distinction (`Window Closed` vs `Hide to Tray` vs `Background Agent Runtime` vs `Full Shutdown`).
  3. `AutomationEngine::tick_once` (`engine.rs:1961-1964`) passes `None`/`&[]` for recent workflow failures, unavailable services, and VRAM overrides, preventing live condition triggers from observing backend telemetry.

### 2.3 Personal Context, Memory, Goals & Projects (`son-memory`, `son-profiles`)
- **What Exists:** L1 `WorkingMemory` (`history.jsonl`), L2 `StructuredMemory` (`son_structured.db` with `user_preferences`, `facts`, `enrolled_people`, `episodic_events`, unused `conversation_summaries`, `whatsapp_contacts`), and L3 `VectorStore` (`son_vectors.db`). `ProfileManager` isolates credentials/providers/connectors/skills under `profiles/<id>/`.
- **Key Gaps:**
  1. Zero schema or implementation for **Goals**, **Milestones**, **Projects**, or continuous progress tracking.
  2. `conversation_summaries` has zero CRUD queries; side conversations & controlled cross-conversation context do not exist.
  3. `facts` has no `pinned`, `excluded`, `decay_score`, `expires_at`, `provenance`, `confirmation_status`, or `sensitivity` columns.
  4. `ProfileRecord.work_context` and `project_context` are saved in `profile.json` yet never injected into `PromptBuilder::build_system_prompt`.

### 2.4 Browser, Computer Use, Connectors, Skills & Multimodal
- **Browser (`son-browser`):** CDP session/tab/navigation/input/screenshot + SSRF Fetch interception + Defender download safety works cleanly; lacks persistent profile registry, **Credential Broker** (plaintext `fill()` passes secrets in tool args), and `WinJobObject` containment.
- **Windows Isolation (`son-windows`, `son-execution`):** `WinJobObject` and `DpapiSecretVault` are real; zero `CreateRestrictedToken` / `AppContainer` usage and `WinJobObject` covers only Python workers (not Chromium, MCP, or Controlled Shell). No honest `IsolationLevel` posture enum exists.
- **Connectors (`son-connectors`):** Only GitHub & Google Calendar implemented via hardcoded `match` blocks (`ConnectorKind`). Binary `read_only` bool instead of 3 permission tiers (`AskEveryTime`, `AllowSpecificActions`, `ReadOnly`). Missing SDK registry & Gmail/Drive/Outlook/Calendar/OneDrive/Slack/Notion implementations. `ActionExecutor` `approval_id` not forwarded automatically from `register_tools` handler.
- **Skills (`son-core/skills.rs`):** Declarative `SKILL.md` prompt injection works; `SkillKind::PythonWorker` unimplemented, frontmatter `permissions` un-enforced, zero dynamic skill creation + static-analysis/sandbox test gate.
- **Multimodal & Artifacts (`son-vision`, `son-voice`, `son-python-runtime`):** `VisionManager` locked to Ollama (bypasses `ProviderRouter`); no image generation controls; no post-generation document/artifact integrity verification.

---

## 3. Technical Debt Summary
1. Monolithic `process_request_with_stream` ReAct loop (`orchestrator.rs`) instead of composable `AgentEngine` stages.
2. Shared global `son_workflows.db` / `son_automations.db` breaking true multi-profile task/automation isolation.
3. Unbound `approval_id` propagation in `ConnectorManager::register_tools`.
4. Unused `conversation_summaries`, `ProfileRecord.work_context`, and `ThinkingTracker::ExecutionPlan`.
5. Plaintext browser `fill()` without credential brokering.
