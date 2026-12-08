# Agent Evaluation Results (`AGENT_EVALUATION_RESULTS`)

## Evaluation Harness

All V6.0 coworker behavioral scenarios and autonomy boundaries are verified automatically in `crates/son-ipc/tests/agent_v6_scenarios.rs` (`cargo test -p son-ipc --test agent_v6_scenarios`) against real `SonOrchestrator`, `ProtocolDispatcher`, SQLite WAL stores, `WinJobObject` process containment, `.staged/` skill static analysis, and local `axum` HTTP mocks.

| Scenario | Capability Under Test | Verification Method | Result |
|---|---|---|---|
| **Scenario A** | Intent resolution & clarification-before-acting (`detect_clarification_need`) | Ambiguous request ("handle my inbox" / "clean up") vs grounded request through `AgentIntentResolver` | **PASS** — clarification triggered on underspecified input |
| **Scenario B** | Memory grounding, user governance (`pin_fact`, `exclude_fact`), & cross-conversation recall | `memory.add`, `memory.pin`, `memory.exclude`, `conversation.create/message`, context injection | **PASS** — pinned facts prioritized; excluded facts suppressed |
| **Scenario C** | Plan construction, dependency ordering, & `Goal -> Execution Plan` conversion | `project.create`, `goal.create`, milestone rollup, & execution blueprint generation | **PASS** — deterministic dependency DAG & 100% rollup on milestone completion |
| **Scenario D** | Scoped connector trust (`read_only`, `ask_every_time`, `allow_specific_actions`) & `_approval_id` injection | Local `axum` mock HTTP servers + `ActionExecutor::execute` canonical argument approval hash | **PASS** — unauthorized writes blocked (`ask_every_time` & `read_only`); approved writes execute cleanly |
| **Scenario E** | Windows execution isolation (`WinJobObject`, `IsolationLevel`, `BrowserCredentialBroker`) | Real Win32 Job Object creation + DPAPI-backed credential broker origin & approval gate | **PASS** — untrusted HTTP origin denied; approved HTTPS origin allowed |
| **Scenario F** | Durable background runtime, SQLite WAL leases, & tray residency posture | `runtime.set_posture` (`ui_closed_tray_resident_background_active`), lease reclaim, `runtime.recover_stale` | **PASS** — profile-isolated workflow & automation DBs + lease recovery verified |
| **Scenario G** | Dynamic skill staging & AST/pattern safety gate + executable permissions | `skill.propose_and_validate`, `.staged/` quarantine on dangerous scripts, `skill.check_permission` | **PASS** — unsafe shell/eval patterns quarantined; allowlisted tool permissions enforced |
| **Scenario H** | Disk-backed artifact structural verification | `research.verify_artifact` against real PDF, OpenXML `.docx`/`.xlsx`, JSON, Markdown, and PNG files | **PASS** — rejects empty/malformed headers; validates structural magic bytes |
| **Autonomy Boundaries** | Loop limits (`AgentLoopLimits`, `AgentLoopGuard`) & Read-Only vs Safe-Execute mode gates | Repeated-tool / max-step loop breaker & mode boundary assertions | **PASS** (`3 passed; 0 failed` in `0.54s` debug) |

## Caveats

- Live third-party cloud LLM smoke tests (`OpenAI`, `Anthropic`, `Gemini`) in `son-providers/tests/live_providers.rs` **skipped** because `SON_TEST_OPENAI_API_KEY`, `SON_TEST_ANTHROPIC_API_KEY`, and `SON_TEST_GEMINI_API_KEY` were not set in the environment.
- Local **Ollama** streaming smoke (`live_tier_c_local_ollama_streaming_smoke_if_running`) ran **live** against host model `qwen3-vl:8b` (`ttft_ms=15201.9`, `total_ms=15240.5`, **LIVE_PASS**).
- External connector HTTP flows (GitHub, Google Calendar, Gmail, Google Drive, Microsoft Graph, Slack, Notion) were tested against deterministic local `axum` mock HTTP endpoints rather than live external vendor production tenants.
