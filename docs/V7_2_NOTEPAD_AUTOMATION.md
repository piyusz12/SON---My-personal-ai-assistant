# SON V7.2 — Deterministic Windows 11 Tabbed Notepad Automation

**Date:** 2026-12-26  
**Source Change:** `crates/son-windows/src/window.rs` (`WindowManager::send_text_to_child_edit`)  
**Repeatable Integration Test:** `crates/son-windows/tests/v72_notepad_reliability.rs`

## 1. Root Cause of V7.1 `typed_ok=False`

1. Windows 11 Notepad is **single-instance tabbed**: calling `notepad.exe` hands control to the running Notepad host window and exits the launcher PID immediately, so blind `WScript.Shell.AppActivate(new_pid)` failed (`False`) and risked targeting an existing tab (`'*son_demo_c_note.txt - Notepad'`).
2. `WindowManager::send_text_to_child_edit` previously returned the **first** matching `RichEditD2DPT` control from `EnumChildWindows` without checking `IsWindowVisible(hwnd)` — risking delivery to a hidden background tab control.

## 2. Root-Cause Fix Implemented

- Updated `enum_edit_proc` in `crates/son-windows/src/window.rs` to **prefer `IsWindowVisible(hwnd).as_bool() == true`** among `RichEditD2DPT` / `Edit` / `RICHEDIT*` child controls, keeping the first match only as a non-visible fallback.
- Created isolated repeatable test `v72_notepad_reliability.rs`:
  - Creates a fresh empty file inside `%TEMP%\son_v72_np_<pid>.txt` (never modifies existing user documents).
  - Resolves and activates the Notepad window specifically by that unique filename.
  - Verifies active tab title matches the unique filename before typing.
  - Calls `WindowsComputerUse::enter_text` (semantic UIA `ValuePattern` → visible-child Win32 `WM_CHAR` → focus + Unicode `SendInput`).
  - Verifies UIA readback contains exact payload AND saves via allowlisted `send_approved_hotkey(&["ctrl","s"])`, verifies disk bytes match, then closes ONLY the verified isolated tab via `send_approved_hotkey(&["ctrl","w"])` and removes the temp file.

## 3. Live Physical-Desktop Execution Evidence (`2026-12-26`)

```text
PHASE 1 [launch]: spawned notepad.exe with C:\Users\piyush\AppData\Local\Temp\son_v72_np_26064.txt
PHASE 2 [window_activation]: found hwnd=526258 title='son_v72_np_26064.txt - Notepad' (1260.5ms)
PHASE 3 [tab_activation]: confirmed active tab title='son_v72_np_26064.txt - Notepad'
PHASE 4 [text_input]: adapter=NativeWin32 (572.6ms)
PHASE 5 [text_verification]: verified readback contains payload (37 chars)
CLEANUP [disk_verified]: confirmed saved file contains payload (37 bytes)
test v72_notepad_isolated_tab_launch_activate_type_and_verify ... ok (2.36s)
```

- **Status:** **PASS (Physical Hardware Verified)** — all 5 phases plus disk round-trip confirmed deterministically.
