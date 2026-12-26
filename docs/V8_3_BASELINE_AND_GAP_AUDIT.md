# SON V8.3 — Baseline & Gap Audit

**Milestone:** Project Skydive — Prototype Completion & Reliability  
**Date:** 2026-12-26  
**Branch / HEAD:** `rustification` @ `0f191f7` (with all V8.2 modifications preserved untouched)

## 1. Repository & Runtime Baseline
- **Working Tree:** Preserved all V8.2 modified/untracked files (`13` modified at start, `multimodal_v82.rs`, `v82_multimodal_skydive.rs`, `11` `docs/V8_2_*.md` reports, `docs/evidence/`, `memory/`, `rc-staging/`). Zero resets, stashes, deletions, or commits performed.
- **Installed Ollama Models (Verified Live via `ollama list` / `ollama ps`):**
  - `mimo-v2.6:latest` (`6.6 GB`)
  - `qwen3.5:4b` (`3.3 GB`)
  - `qwen3-vl:8b` (`6.1 GB`)
  - `nomic-embed-text:latest` (`274 MB`)
  - `Qwen3:8b` (`5.2 GB`, loaded `100% GPU`, `5.6 GB`, `4096` ctx)
- **Live Running Processes (Untouched):**
  - `son-backend.exe` PID `27736` (`C:\AI\SON\target\release\son-backend.exe`)
  - `SON.Desktop.exe` PIDs `7520`, `17768`, `30024` (`C:\AI\SON\SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe`)

## 2. Investigation of Previous `Get-Process` Exit Code 1
- Ran: `Get-Process -Name "SON.Desktop","son-backend","notepad" -ErrorAction SilentlyContinue; Write-Output "PROC_LAST_EXIT=$LASTEXITCODE ?=$($?)"`
- **Observed Result:** `PROC_LAST_EXIT=0 ?=False` (stdout printed all 4 active SON processes and omitted `notepad`).
- **Conclusion (Empirical Evidence):** PowerShell sets `$? = $false` when *any* queried process name (`"notepad"`) is absent even with `-ErrorAction SilentlyContinue`. It was **zero matching `notepad` processes**, NOT a failure or crashed command.

## 3. Gaps Identified Entering V8.3
1. **Scenario F Intent-Routing Failure:** `execute_live_task` (`live_handlers.rs`) prepended `"Live Computer task goal:\n{goal}\n\nCurrent desktop context...\n<untrusted_external_content>..."` into `req.message`, burying the bare user command and causing `IntentRouter` + `qwen3.5:4b` to respond conversationally (`tools: []`). Additionally, `IntentRouter::classify` only matched exact `"list open windows"` — missing `"List open windows right now"`.
2. **Missing Demonstrable Coworker Workflow in WPF:** V8.2 lacked an explicit `Task -> Plan -> Approval -> Execute -> Verify -> Output Path` flow inside `Live Session` (explicit destination folder picker, `Approve & Save` / `Reject`, independent `read_file` SHA-256 verification, and `Open File` / `Show Folder`).
3. **Unnecessary VLM Swaps:** Non-layout browser/UIA questions could still trigger `qwen3-vl:8b` swaps (~`43–51 s` round-trip) when CDP DOM or rich UIA text already provided the needed facts.
4. **Missing System RAM & Kill-Switch Approval Revocation:** `SchedulerSnapshot` omitted `SystemMonitor` RAM telemetry, and `trigger_atomic_kill_switch` did not explicitly revoke an active `PendingWorkflowPlan`'s `ApprovalManager` ticket.
