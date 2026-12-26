# SON V8.0.1 — Autonomous Intelligence Validation & Hardening Plan

**Date:** 2026-12-26  
**Repository:** `C:\AI\SON` (`rustification` @ `5a32aad`, `118` status entries preserved untouched)  
**Active Ollama Server:** `http://localhost:11434` (`ollama 0.40.25`)  
**Installed Models (Verified via `ollama list` + `/api/tags`):**
- `Qwen3:8b` (`5.2 GB` / `4.87 GiB` — preferred planner)
- `mimo-v2.6:latest` (`6.6 GB` / `6.10 GiB`)
- `qwen3.5:4b` (`3.3 GB` / `3.10 GiB`)
- `qwen3-vl:8b` (`6.1 GB` / `5.72 GiB`)
- `nomic-embed-text:latest` (`274 MB` / `0.26 GiB`)

**GPU Baseline (`nvidia-smi`):** NVIDIA GeForce RTX 4060 Laptop GPU, `1,048 MiB` used / `6,909 MiB` free / `8,188 MiB` total, `8%` util, `44.32°C`.

## 1. Specific Gaps Identified Before Code Changes

1. **Unverified live `Qwen3:8b` planning:** `project.plan` with `use_llm: true` has never been soak-tested against live local `Qwen3:8b` across all 10 objective categories (including thinking-tag behavior, timeouts, JSON validity, tool hallucination, and dependency correctness).
2. **Multi-turn plan refinement & completed-task preservation:** Calling `project.plan` repeatedly with new constraints currently lacks explicit constraint accumulation and risks overwriting `Completed` task rows if step IDs collide.
3. **Structured context summary taxonomy:** `summarize_project_context` currently mixes memories/decisions/goals without separating **Confirmed facts**, **Pending decisions**, **Assumptions**, and **Unknown information**.
4. **LLM failure transparency:** Need explicit verification of malformed JSON, nonexistent tools, circular dependencies, timeouts, Ollama disconnection, and context overflow — guaranteeing invalid plans are never executed and fallback status is explicitly surfaced.
5. **Populated-data WPF visual QA:** Previous screenshots captured only empty/unselected states; populated multi-project, multi-status task, artifact, decision, memory, and digest renders must be verified visually in both Obsidian Dark and Porcelain Light themes.

## 2. Validation Sequence

1. Run live `Qwen3:8b` planning suite across all 10 objective categories (`project.plan` with `use_llm: true`, isolated `SON_ROOT_DIR`), recording exact prompts, outputs, failures, cold/warm latency, token usage, VRAM, and RAM.
2. Run 10 multi-turn planning sequences refining constraints while verifying objective retention, dependency preservation, and zero task duplication.
3. Apply minimal targeted hardening fixes uncovered by Steps 1–2 (constraint accumulation + completed-task preservation + explicit 4-bucket context summary taxonomy + honest validation error surfacing).
4. Test malformed/invalid LLM plans, nonexistent tools, circular dependencies, timeout, disconnected Ollama, and context overflow.
5. Run live execution/verification/cancellation/recovery suite across 7 task types in isolated `%TEMP%` directories.
6. Validate memory quality (duplicate prevention, conflicts, deletion affecting retrieval, 4-bucket summary) and 2-profile isolation across backend restart.
7. Launch isolated populated backend + `SON.Desktop.exe --visual-qa-dir=...` to capture populated Obsidian Dark & Porcelain Light screenshots of `GoalsProjectsView`.
8. Run regression suite (`cargo clippy`, Rust unit/scenario tests, WPF Release build + tests, Python `pytest`/`ruff`, live IPC) and publish all 9 `docs/V8_0_1_*.md` reports.

## 3. Preservation Boundaries

- Zero model inventory changes; zero silent cloud fallback.
- Zero modifications to `dist\`, `rc-staging\SON-V7.2-RC1\`, `rc-staging\SON-V7.2-RC2\`, or real `C:\AI\SON\memory\` / `data\`.
- Zero RC3 packaging, Git commits, pushes, resets, or cleans.
