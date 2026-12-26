# SON V8.0.1 — Populated Project Workspace Visual QA

**Date:** 2026-12-26  
**Evidence Directory:** `docs/evidence/v801_populated_qa/` (`36` screenshots, `WPF_EXIT=0`)  
**Harness:** `run_v801_populated_wpf_qa.py` — live `target\release\son-backend.exe` + `SON.Desktop.exe --visual-qa-dir=...` sharing an isolated `%TEMP%` `SON_ROOT_DIR` (`0` mock IPC clients; zero modifications to user DBs or `%LOCALAPPDATA%\SON`).

## 1. Populated Data Sources (Honest Labelling)

- **Via Live IPC:**
  - `3` projects (including long title `"SON Reliability & Autonomous Execution Hardening Program"` to test truncation, plus paused project `"Release Packaging Hygiene"` and active `"Async Rust Runtime Comparison"`).
  - Planned DAG (`3` tasks); `s1_scan_repo` executed live via `WorkflowEngine` → **`completed`** (`1/3 verified (33%)`).
  - Goal + `2` milestones (`1` completed → `50%`).
  - Attached verified Markdown artifact (`architecture_report.md`), active decision, confirmed project memory (`RTX 4060`), and working-context assumption (`Qwen3:8b warm TTFT`).
- **Seeded Directly in Isolated `%TEMP%` DB (for visual badge QA):**
  - `s2_check_vcs` → `blocked` (`manual_verification_required_non_idempotent`)
  - `s3_verify_baseline` → `waiting_for_approval` (`autonomy_gate_approval_required`)

## 2. Visual Defects Caught & Fixed

1. **Long project title overlapped right-hand `L2 | active` badges:** Converted Project, Task, and Artifact card headers in `SON.Desktop/Views/GoalsProjectsView.xaml` to 2-column `<Grid>` (`Width="*"` with `TextTrimming="CharacterEllipsis"` + `Width="Auto"` badge stack).
2. **Tight vertical spacing on wrapped action toolbar:** Added `Margin="0,3,6,3"` on all toolbar buttons, combo box, and labels inside `<WrapPanel>`.
3. **Artifact metadata restoration check:** Confirmed `ValidityLabel` and `VerificationDetail` stay cleanly inside `Grid.Column="0"` beside the `Open` button.

## 3. Verified Post-Fix Screenshots (`docs/evidence/v801_populated_qa/`)

- **Obsidian Dark (`dark_GoalsProjects.png`):** Long title trims cleanly (`"SON Reliability & Autonomous Exe..."`) with zero badge overlap; `1/3 verified (33%)` real progress shown; all 6 tabs (`Tasks`, `Goals`, `Artifacts`, `Decisions`, `Memory`, `Digest`) sit on 1 crisp horizontal row with legible contrast; amber recovery notes render clearly under `blocked` and `waiting_for_approval` cards.
- **Porcelain Light (`light_GoalsProjects.png`):** Matching clean alignment, zero clipping, readable badges and buttons across all 3 populated projects and 3 DAG task cards.
- **Build & Regression:** `dotnet build SON.Desktop\SON.Desktop.csproj -c Release --no-restore` → `0` warnings, `0` errors (`17.38 s`); `SON.Desktop.Tests` Release → **`93/93 PASS`** (`5 s`).
