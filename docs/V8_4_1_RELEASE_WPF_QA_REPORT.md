# SON V8.4.1 — Release WPF UI Automation & Visual QA Report

**Date:** 2026-12-27  
**Desktop executable:** `C:\AI\SON\build-v841-release-acceptance\bin\SON.Desktop\release\SON.Desktop.exe` (`SON.Desktop.dll` SHA-256 `7DA5FE56627A79C54614E5C6CCF8991418106C1CA9105C2DC749BF4105DD7197`)  
**Backend executable:** `C:\AI\SON\target-v841-release-acceptance\release\son-backend.exe`  
**Harness:** [run_v841_release_wpf_uia.ps1](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/run_v841_release_wpf_uia.ps1)  
**Raw UIA report:** [v841_release_uia_report.json](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/v841_release_uia_report.json)

## 1. Real Windows UI Automation Flow (`"ok": true`, `26 s`)

Spawned PIDs: Release backend `28004`, Release WPF `44792`, isolated Python loopback portal `17836`.

| UIA Step | Observed Result |
|---|---|
| Navigate to `Live Session` & click `LiveStartBtn` | Connected live; `MultiAppActiveAppText == "SON Desktop"` |
| Enter `http://127.0.0.1:18842/portal` & click `LiveOpenNavigateBtn` | `Loaded: SON V8.4.1 Release UIA Portal ... in 44 ms [Injection indicator fenced]` |
| Click `MultiAppPlanBtn` (`browser_explorer_notepad`) | `waiting_for_approval`; `qwen3.5:4b` `2,989 ms`; **`SHA-256: 795b1eb2ed6164c7…`** + redacted preview visible |
| Click `MultiAppApproveBtn` (`Approve & Run`) | `completed` (`1 ms` write + `1 ms` verify); `v841_uia_summary.md` `869 B`, SHA-256 prefix **`795b1eb2ed6164c7`** (exact match!), opened in Notepad PID `39900` |
| Re-plan `v841_uia_killed.md` & click `LiveKillSwitchBtn` (`STOP`) | `kill_ui_dispatch_ms: 5.3 ms`; backend Kill Switch `534.0 ms` (`workflows=1, browsers=1`); `STAGE == "Interrupted"`, `TASK STATUS == "cancelled"`, `killed_file_absent: true` |

## 2. Fresh Release Screenshots Inspected

- **Live Connected Release (Approval Pending + SHA-256 + Preview, Dark):** [rel841_01_approval_pending_dark.png](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/rel841_01_approval_pending_dark.png)
- **Live Connected Release (Completed + 4 Verified Steps, Dark):** [rel841_02_completed_dark.png](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/rel841_02_completed_dark.png)
- **Live Connected Release (Kill Switch Interrupted / Cancelled, Dark):** [rel841_03_kill_interrupted_dark.png](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/rel841_03_kill_interrupted_dark.png)
- **Release Theme Render — Obsidian Dark:** [visual_qa/dark_LiveComputer.png](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/visual_qa/dark_LiveComputer.png)
- **Release Theme Render — Porcelain Light:** [visual_qa/light_LiveComputer.png](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/visual_qa/light_LiveComputer.png)

## 3. Visual QA Findings & Minor Non-Blocking Notes

- `browser_explorer_notepad` renders completely unclipped in both Obsidian Dark and Porcelain Light (`Width="252"`).
- Approval digest, redacted preview, `Approve & Run`, `Reject`, `Plan Multi-App`, `Cancel Task`, `STAGE: Interrupted`, and `TASK STATUS: cancelled` are crisp and legible.
- **Minor non-blocking polish note:** Immediately after clicking `STOP` (`rel841_03_kill_interrupted_dark.png`), `TASK STATUS` flipped instantly to `cancelled` while individual step rows awaited the next 1.2 s poll tick to refresh from `waiting_for_approval` to `cancelled`. Also `INFERENCE STATUS` transiently showed `responding (qwen3.5:4b)` / GPU `92% · 69 °C` as Ollama wrapped up the interrupted second summary generation.
- **Hardware telemetry recorded in live Release UIA screenshots:** VRAM `4,994–5,013 / 8,188 MiB`, GPU temp `44–54 °C` idle (`69 °C` under active inference), System RAM `12.3–12.9 / 15.3 GB`, `0` model swaps, `0` dropped frames.
