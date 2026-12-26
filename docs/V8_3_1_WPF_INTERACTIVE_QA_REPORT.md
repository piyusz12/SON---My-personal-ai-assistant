# SON V8.3.1 — Connected WPF Interactive QA Report

**Milestone:** Final Prototype Acceptance & Browser Computer-Use Integration  
**Date:** 2026-12-27  
**Method (Honest Label):** `real_connected_wpf_window_invoking_bound_commands_on_isolated_debug_pipe`  
- Launched the actual `SON.Desktop.exe` (Debug build, `SON_IPC_PIPE` + `SON_IPC_TOKEN` pointing to isolated Debug `son-backend.exe` + real Chrome CDP + real local Ollama RTX 4060).
- Invoked the actual bound `RelayCommand`s on the live rendered `MainWindow` / `LiveComputerViewModel` via `--verify-v831-dir`.
- **What this proves:** Real connected WPF ↔ IPC ↔ Backend ↔ Chrome CDP ↔ Ollama ↔ Filesystem ↔ SHA-256 UI lifecycle, live telemetry binding, and Dark/Light visual usability.
- **What remains pending:** Physical human mouse-click walkthrough against **Release** `SON.Desktop.exe` (deferred because user's 3 Release `SON.Desktop.exe` windows + `son-backend.exe` PID `27736` remained open and untouched).

## 1. Recorded Results ([v831_wpf_interactive_report.json](file:///C:/AI/SON/docs/evidence/v831_final_acceptance/v831_wpf_interactive_report.json))
- `ipc_connected`: **`true`**
- `session_started`: **`true`**
- `browser_session_id`: **`brsess_7a7d39d56bfb4e6a9abefed5530bb65e`**
- `browser_final_url`: **`http://127.0.0.1:49887/portal`** (`121 ms`, `[Injection indicator fenced]`)
- `reject_plan_pending`: **`true`**, `reject_file_exists`: **`false`**
- `plan_pending_approval`: **`true`**, `file_existed_before_approve`: **`false`**
- `plan_source`: **`browser_cdp: SON V8.3.1 Test Portal (http://127.0.0.1:49887/portal)`**
- `has_verified_artifact`: **`true`**, `artifact_exists`: **`true`**, `open_file_dir_exists`: **`true`**
- `artifact_detail`: **`Read back 1780 bytes; SHA-256 matches approved summary (c04b133c9c85…).`**
- `kill_switch_engaged`: **`true`**, `browser_cleared_after_kill`: **`true`**

## 2. Visual Inspection of Real Connected Screenshots
- [wpf_02_browser_navigated_dark.png](file:///C:/AI/SON/docs/evidence/v831_final_acceptance/wpf_02_browser_navigated_dark.png): Live `Observing` badge, real VRAM `4626 / 8188 MiB`, GPU `1% · 51 °C`, RAM `10.0 / 15.3 GB`, `Loaded: SON V8.3.1 Test Portal (http://127.0.0.1:49887/portal) in 121 ms [Injection indicator fenced]`.
- [wpf_03_plan_approval_dark.png](file:///C:/AI/SON/docs/evidence/v831_final_acceptance/wpf_03_plan_approval_dark.png): Live `Waiting for Approval`, `qwen3.5:4b`, VRAM `4603 / 8188 MiB`, GPU `88% · 72 °C`, RAM `10.6 / 15.3 GB`, steps `[completed] / [waiting_for_approval] / [pending]`, `Approve & Save` & `Reject` buttons, exact clean destination path without `\\?\`, and Markdown preview!
- [wpf_04_verified_artifact_dark.png](file:///C:/AI/SON/docs/evidence/v831_final_acceptance/wpf_04_verified_artifact_dark.png) & [wpf_05_verified_artifact_light.png](file:///C:/AI/SON/docs/evidence/v831_final_acceptance/wpf_05_verified_artifact_light.png): Clean **`Completed`** state, green **`Verified Output Artifact`** card with **`Open File`** and **`Show Folder`** buttons, readable in both Obsidian Dark and Porcelain Light!
- [wpf_06_kill_switch_light.png](file:///C:/AI/SON/docs/evidence/v831_final_acceptance/wpf_06_kill_switch_light.png): Displayed **`EMERGENCY STOP complete in 398.9ms (turns=0, workflows=1, browsers=1).`** and **`CDP browser closed by Kill Switch.`**
  - **Defect caught by visual inspection & fixed:** The `STAGE` pill still displayed `"Completed"` until the next `1200 ms` poll tick. Immediately patched `KillSwitchAsync()` in [LiveComputerViewModel.cs](file:///C:/AI/SON/SON.Desktop/ViewModels/LiveComputerViewModel.cs) to set `ActivityState = "interrupted"`, `ActivityLabel = "Interrupted"`, and `WorkflowStageText = "Interrupted"` immediately on click.

*Note:* `Open File` / `Show Folder` buttons were verified as enabled with verified existing file/directory (`open_file_dir_exists: true`); shell launch was intentionally skipped in automated mode to avoid stealing focus with stray Explorer/Notepad windows.
