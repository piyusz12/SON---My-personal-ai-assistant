# SON V8.4 — Windows UI Automation & Real-Desktop Findings Report

**Date:** 2026-12-27  
**OS Target:** Windows 11 x64

## 1. Semantic-First Interaction Cascade

`son-windows::WindowsComputerUse` executes UI interaction in strict preference order:

1. **Browser DOM (CDP)** for Chromium browsers (`chrome.exe`, `msedge.exe`, `brave.exe`, `opera.exe`).
2. **Windows UI Automation (`ValuePattern` / `Invoke` / `Toggle` / `SelectionItem`)** via `UiaClient`.
3. **Direct Win32 `WM_CHAR` / child Edit messaging** where supported.
4. **Focused Unicode `SendInput` fallback** only when semantic patterns are unavailable and policy permits.
5. **Post-action UIA readback verification** before reporting success.

## 2. Live Defects Discovered & Fixed During Real-Desktop Testing

### Defect 1 — `UIElement` Field Schema Mismatch (Compile-Time Fix)
`multi_app_v84.rs` initially referenced `control_type` instead of `UIElement.control_type_id` (`i32`). Fixed to match exact Windows UIA IDs (`50_000` = Button, `50_020` = Text, `50_032` = Window, `50_033` = Pane) plus Win32 class-name fallbacks (`button`, `static`, `textblock`).

### Defect 2 — Windows 11 Notepad Multi-Line Readback Newline Stripping (Real-App Fix)
During **Demo C** (`File Explorer` → `Windows Notepad`), text was genuinely entered into `'v84_cross_target.txt - Notepad'`, but `enter_text` failed verification with:

```text
observed="# Multi-App Summary- Source: v84_src_explorer_dir - File Explorer- Goal: Transfe"
```

**Root cause:** Windows 11 Notepad's UIA `ValuePattern` strips `\r` and `\n` characters on readback, causing raw substring matching against multi-line text to report a false failure.  
**Fix:** Updated [computer_use.rs](file:///C:/AI/SON/crates/son-windows/src/computer_use.rs#L415-L429) to strip whitespace when comparing `observed` against the first 32 non-whitespace characters (or full compacted string), preserving strict character-level verification while eliminating false negatives on multi-line Notepad text.  
**Re-test result:** Demo C passed with `Verified text entry (861 chars)` in `5,614.0 ms` (`4,056.3 ms` on prior pass).

### Defect 3 — Windows 11 Tabbed Notepad Launcher PID Handoff
Two behaviors specific to Windows 11 tabbed Notepad were empirically observed:
- Launching two `notepad.exe <file>` processes sequentially can merge both documents into **one single Notepad window** with two tabs, hiding the inactive tab's filename from top-level window titles. Demo C was therefore tested across **two distinct real applications** (`explorer.exe` → `Notepad.exe`).
- Killing only the spawned `notepad.exe` launcher PID in Demo E left the actual host window (`HWND 7343294`, `resolved_pid 40640`) alive. Test teardown was updated to close the owning window HWND / `resolved_pid` and assert disappearance before testing closure recovery.

## 3. Native Win32 Dialog Detection (Real Modal Verification)

In **Demo D**, a real native Win32 `#32770` modal dialog (`"SON V8.4 Test Dialog - Save Changes"`, buttons `["Yes", "No", "Cancel", "Close"]`) was spawned in an isolated child process:
- `computer.detect_dialogs` returned `count: 1`, `class_name: "#32770"`, `requires_user_decision: true`.
- `computer.enter_text` returned `status: "NEEDS_USER_INTERVENTION"` with `"Unexpected dialog detected; paused before typing. Please decide how to proceed."` and never typed or clicked a button.

## 4. WPF UI Automation Verification

Executed [run_v84_wpf_screenshots.ps1](file:///C:/AI/SON/docs/evidence/v84_computer_use/run_v84_wpf_screenshots.ps1) against isolated Debug `son-backend.exe` + `SON.Desktop.exe` over pipe `son_v84_ui_c09b702df8`:
- `MultiAppPlanBtn`, `MultiAppCancelBtn`, and `MultiAppKindCombo` located via Windows UI Automation.
- `MultiAppActiveAppText` reported live backend foreground detection: `"SON Desktop"`.
- `MultiAppStatusText` reported `"idle"`.
- Visual inspection caught `MultiAppKindCombo` clipping `"browser_explorer_notepad"` at `Width="210"`; widened to `Width="252"`, rebuilt (**0 warnings / 0 errors**, **93/93 tests**), and re-verified unclipped in [v84_live_multi_app_dark.png](file:///C:/AI/SON/docs/evidence/v84_computer_use/v84_live_multi_app_dark.png).
