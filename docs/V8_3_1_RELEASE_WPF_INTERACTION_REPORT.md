# SON V8.3.1 — Release WPF Interaction Report

**Milestone:** Final Release Acceptance Closure  
**Date:** 2026-12-27  
**Method (Honest Label):** **Windows UI Automation (`System.Windows.Automation`)** interacting with the **real visible isolated Release `SON.Desktop.exe`** (`PID 29232`) connected via dedicated pipe `\\.\pipe\son_v831_rel_06b7927b44` to the **isolated Release `son-backend.exe`** (`PID 26792`). No ViewModel methods or test hooks were invoked directly in place of visible UI controls.  
*Note:* This is automated Windows UI Automation against real controls, not claimed as physical human mouse clicks.

## 1. Evidence Files
- Script: [run_release_uia_acceptance.ps1](file:///C:/AI/SON/docs/evidence/v831_release_acceptance/run_release_uia_acceptance.ps1)
- Raw JSON: [v831_release_uia_report.json](file:///C:/AI/SON/docs/evidence/v831_release_acceptance/v831_release_uia_report.json)
- Generated Markdown: [generated_rel_browser_summary.md](file:///C:/AI/SON/docs/evidence/v831_release_acceptance/generated_rel_browser_summary.md)

## 2. Step-by-Step UIA Interaction Results
| Step | Action on Visible Release Control | Result | Measured Evidence |
|---|---|---|---|
| 01 | Click sidebar `Live Session` | **PASS** | Opened with live VRAM/RAM telemetry (`has_vram_or_ram: true`, `stage: "Idle"`) |
| 02 | Click `LiveStartBtn` (`Start`) | **PASS** | Stage transitioned to `Observing` ([rel_01_live_started_dark.png](file:///C:/AI/SON/docs/evidence/v831_release_acceptance/rel_01_live_started_dark.png)) |
| 03 | Enter URL in `LiveBrowserUrlBox`, click `LiveOpenNavigateBtn` | **PASS** | Loaded `http://127.0.0.1:54979/portal` in **`69 ms`**, `[Injection indicator fenced]`, VRAM `1,021 / 8,188 MiB`, GPU `17% · 45 °C`, RAM `10.9 / 15.3 GB` ([rel_02_browser_navigated_dark.png](file:///C:/AI/SON/docs/evidence/v831_release_acceptance/rel_02_browser_navigated_dark.png)) |
| 04 | Plan `rel_rejected.md` → click `LiveRejectPlanBtn` (`Reject`) | **PASS** | Pending gate appeared; after Reject, `rel_rejected.md` `file_exists: false` |
| 05 | Plan `rel_browser_summary.md` → verify gate | **PASS** | `Waiting for Approval`, `qwen3.5:4b` in **`4,873 ms`**, VRAM `4,760 / 8,188 MiB`, GPU `93% · 70 °C`, RAM `12.2 / 15.3 GB`, `existed_before_approve: false` ([rel_03_plan_approval_dark.png](file:///C:/AI/SON/docs/evidence/v831_release_acceptance/rel_03_plan_approval_dark.png)) |
| 06 | Click `LiveApproveSaveBtn` (`Approve & Save`) | **PASS** | `3 ms` write + `7 ms` read-back verify, **`1,639` bytes**, SHA-256 `36066384d7622d2e6cb52964725fcbc19406946301b77b2a0f4427b5afe83809`, prefix displayed in UI ([rel_04_verified_artifact_dark.png](file:///C:/AI/SON/docs/evidence/v831_release_acceptance/rel_04_verified_artifact_dark.png)) |
| 07 | Click `LiveOpenFileBtn` & `LiveShowFolderBtn` | **PASS** | Both invoked cleanly via UIA (*note:* `new_notepad_count: 0` because `.md` opens via the OS default Markdown handler rather than spawning a new `notepad.exe`) |
| 08 | Click `Toggle Theme` | **PASS** | Switched visibly to **Porcelain Light** with toast `Theme: Porcelain Light` ([rel_05_verified_artifact_light.png](file:///C:/AI/SON/docs/evidence/v831_release_acceptance/rel_05_verified_artifact_light.png)) |
| 09 | Click `LiveKillSwitchBtn` (`STOP`) | **PASS** | **Post-patch verified:** top pill AND `STAGE` badge updated immediately to **`Interrupted`**; `EMERGENCY STOP complete in 108.1ms (turns=0, workflows=1, browsers=1).`; `CDP browser closed by Kill Switch.` ([rel_06_kill_switch_interrupted_light.png](file:///C:/AI/SON/docs/evidence/v831_release_acceptance/rel_06_kill_switch_interrupted_light.png)) |
| 10 | Post-kill requests in UIA PowerShell helper | *Note* | Returned `UNAUTHORIZED` because each `Invoke-PipeRequest` call opened a fresh disconnected socket after handshake (auth guard rejected unauthenticated sockets!). Verified explicitly on one persistent authenticated pipe in [v831_release_backend_e2e.json](file:///C:/AI/SON/docs/evidence/v831_release_acceptance/v831_release_backend_e2e.json) (**`8/8` PASSED**). |

## 3. Theme & Visual Inspection Summary
Both **Obsidian Dark** (`rel_01`–`rel_04`) and **Porcelain Light** (`rel_05`–`rel_06`) rendered crisply with zero overlap or clipping across all workflow controls, live telemetry, `Approve & Save` / `Reject`, `Verified Output Artifact`, `Open File` / `Show Folder`, and the fresh post-patch **`Interrupted`** Kill Switch state.
