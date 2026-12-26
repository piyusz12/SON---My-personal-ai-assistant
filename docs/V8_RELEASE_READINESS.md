# SON V8.0 — Release Readiness & Deliverables Index

**Date:** 2026-12-26  
**Branch / HEAD:** `rustification` @ `5a32aad` *(working tree changes preserved; zero auto-commits or pushes)*  
**Status:** **V8.0 End-to-End Engineering Milestone Verified (Unsigned Developer Build)** — **NOT packaged as a signed release or production-certified.**

## 1. Deliverables Checklist (All 9 Reports + Visual QA Evidence)

1. [V8_BASELINE_AUDIT.md](V8_BASELINE_AUDIT.md)
2. [V8_PROJECT_ARCHITECTURE.md](V8_PROJECT_ARCHITECTURE.md)
3. [V8_AGENT_EXECUTION_ENGINE.md](V8_AGENT_EXECUTION_ENGINE.md)
4. [V8_PROJECT_MEMORY.md](V8_PROJECT_MEMORY.md)
5. [V8_TOOL_ORCHESTRATION.md](V8_TOOL_ORCHESTRATION.md)
6. [V8_AUTONOMY_AND_SECURITY.md](V8_AUTONOMY_AND_SECURITY.md)
7. [V8_PERFORMANCE_REPORT.md](V8_PERFORMANCE_REPORT.md)
8. [V8_TEST_REPORT.md](V8_TEST_REPORT.md)
9. [V8_RELEASE_READINESS.md](V8_RELEASE_READINESS.md)
- Visual QA screenshots: `docs/evidence/v8_visual_qa/` (`dark_GoalsProjects.png`, `light_GoalsProjects.png` + 34 shell views)

## 2. Milestones V8.0.1–V8.1.0 Completed End-to-End

- **V8.0.1** Project/Goal data model (additive SQLite migration + lifecycle controls).
- **V8.0.2** Dependency-aware DAG planner (`build_project_plan_draft` + optional `use_llm: true` delegating to `orch.workflow.plan_workflow`).
- **V8.0.3** Persistent execution supervisor (`project.execute_task`, `project.cancel_task`, `project.reconcile`) executing directly via durable `son-workflow`.
- **V8.0.4** Scoped project memory CRUD (`add`/`update`/`delete`, raw-media/secret rejection, TTL, `project.context_summary`).
- **V8.0.5** Unified capability registry (`130` tools via `project.capabilities`).
- **V8.0.6** 5-stage Observe-Act-Verify (`verify_artifact_outcome`, `verify_code_test_outcome`, `verify_browser_outcome`, `verify_workflow_outcome`, live `project.verify_task`).
- **V8.0.7** Persisted proactive settings, quiet hours, item budgets, and authorized read-only `git status --short` repo watches.
- **V8.0.8** Visually verified 6-tab WPF Project & Artifact Workspace (`Obsidian Dark` & `Porcelain Light` checked via rendered screenshots) with `Execute`/`Verify`/`Cancel`, `Memory` CRUD, and `Digest` settings controls.
- **V8.0.9** Autonomy Levels `0–4`, high-impact confirmation gates, monotonic non-escalation, and `WorkflowEngine` actor authorization enforcement.
- **V8.1.0** `v8_coworker_scenarios` (`5/5 PASS`), `verify_v8_full_e2e.py` (`11/11 PASS`, real restart recovery, `ORPHANS=0`), Clippy (`0` warnings), Release backend build, WPF Release build + `93/93` tests, Python `9/9` + `ruff` clean.

## 3. Honest Remaining Gaps Before Production Release

1. **V8 Release Candidate Packaging & Signing:** `dist\` and `rc-staging\SON-V7.2-RC2` stay untouched at V7.2.1; V8 binaries (and Python `ml_ops.py` / `extract.py` fixes) are not yet staged as an RC3 package or Authenticode-signed.
2. **Live `use_llm: true` Planning Soak:** `project.plan` with `use_llm: true` is wired into `orch.workflow.plan_workflow` and compiles/passes Clippy, but a live multi-turn Ollama DAG-drafting soak test with `Qwen3:8b` and multi-hour VRAM pressure testing have not yet been executed.
3. **Interactive Populated-Project Visual QA:** Empty/unselected Dark & Light states of `GoalsProjectsView` are visually verified; capturing a populated project state with multiple active DAG rows and artifacts in the live UI remains a nice follow-on check.
4. **Hardware & Voice Boundaries (Carried from V7.2.1):** Single physical monitor (`125%` DPI), no native `hi-IN` SAPI TTS voice pack, and live room-mic AEC unverified.
