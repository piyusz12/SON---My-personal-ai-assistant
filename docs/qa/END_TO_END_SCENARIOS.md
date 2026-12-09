# End-to-End Product Journeys Test Results (Phase 16)

- **Status:** **PASS** (with external GitHub/Google Calendar APIs exercised via local mock servers rather than live cloud user accounts)

| Journey | Scope Executed | Evidence & Status |
|---|---|---|
| **Test A — Everyday Coworker** | `SON.Desktop.exe` live launch -> Named Pipe auth -> Home/Chat UI + `v5_platform_scenarios` / `e2e_workflow_tests` / `qa_live_ollama` prompt & follow-up continuity | **PASS** (Live Desktop + Ollama verified) |
| **Test B — Research Task** | Ambiguity clarification in `Task` mode -> `AgentContextBuilder` -> Research mode read-only boundary (`PolicyMediator`) -> structural artifact inspection (`research.verify_artifact` DOCX/PDF/MD) | **PASS** (`agent_v6_scenarios`) |
| **Test C — Software Development** | Scoped GitHub connector (`conn.github.create_issue`), fail-closed rejection without approval, approval resolution + execution (`number: 77`), `git status` deterministic routing | **PASS** (Mock API: `agent_v6_scenarios`, `son-connectors/src/lib.rs`) |
| **Test D — Scheduling** | Scoped Google Calendar / Microsoft Graph calendar event validation, approval-gated write vs read-only listing, verified persistence | **PASS** (Mock API: `son-connectors`) |
| **Test E — Persistent Task** | Background posture transition (`ui_closed_tray_resident_background_active`), SQLite lease persistence, `workflow.create` + `automation_create` shutdown -> reboot -> state recovery | **PASS** (`agent_v6_scenarios`, `qa_system_validation`) |
| **Test F — Profile Isolation** | Multi-profile creation (`Friday` / `Nova`), isolated memory/goals under concurrent load, zero leakage across profile switch or isolated `SON_ROOT_DIR` (`BUG-QA-001` fixed) | **PASS** (`qa_system_validation`, `Test60`, live `SON.Desktop.exe`) |
| **Test G — Failure Recovery** | Provider `BudgetExceeded` stops without silent Ollama fallback; Python worker crash auto-restarts once (`restart_count == 1`); workflow/automation databases recover intact cleanly | **PASS** (`qa_system_validation`, `runtime_scenarios`, `scenarios`) |
