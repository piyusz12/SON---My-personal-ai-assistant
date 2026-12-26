# SON V8.4 — Baseline Audit & Repository Preservation

**Date:** 2026-12-27  
**Repository:** `C:\AI\SON`  
**Branch:** `rustification`  
**Git HEAD:** `0f191f7`  
**Working tree status count:** 53 entries (preserved completely; zero resets, stashes, commits, or pushes).

## 1. Preserved V8.3.1 Accepted Baseline

Before any V8.4 code edits were made, a non-destructive snapshot of the accepted V8.3.1 state was captured under [docs/evidence/v84_computer_use/](file:///C:/AI/SON/docs/evidence/v84_computer_use/):

- Working tree patch backup: [v831_baseline_working_tree.patch](file:///C:/AI/SON/docs/evidence/v84_computer_use/v831_baseline_working_tree.patch) (`198,098` bytes)
- Manifest & binary hashes: [v831_baseline_manifest.json](file:///C:/AI/SON/docs/evidence/v84_computer_use/v831_baseline_manifest.json)
  - Accepted isolated Release backend (`target-v831-release-acceptance\release\son-backend.exe`): SHA-256 `5dab5212ca2365b5c613592aa983f1614405496911901c66346aff0bee284ac5`
  - Accepted isolated Release desktop (`build-v831-release-acceptance\bin\SON.Desktop\release\SON.Desktop.exe`): SHA-256 `c1553b3e2de5c6ae76cd7b26beb1e6aa592dde3029d483dd718b9469b95e22e7`
  - No Git tag was applied to `0f191f7` because the accepted V8.3.1 changes resided in the uncommitted working tree; tagging `0f191f7` would have mislabeled the baseline.

## 2. Pre-Existing Running Processes (Verified Untouched Before & After)

| PID | Process | Executable Path | Status |
|---|---|---|---|
| `9888` | `ollama` | `C:\Users\piyush\AppData\Local\Programs\Ollama\ollama.exe` | Preserved |
| `27736` | `son-backend` | `C:\AI\SON\target\release\son-backend.exe` | Preserved |
| `7520` | `SON.Desktop` | `C:\AI\SON\SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe` | Preserved |
| `17768` | `SON.Desktop` | `C:\AI\SON\SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe` | Preserved |
| `30024` | `SON.Desktop` | `C:\AI\SON\SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe` | Preserved |

## 3. Existing Capabilities Reused (Zero Rewrites / Zero Duplicate Engines)

| Subsystem | Existing Component Reused | V8.4 Role |
|---|---|---|
| Core orchestration | `son-core` (`SonOrchestrator`, `LiveSessionManager`) | Hosts `multi_app_store` inside existing `live_sessions.db` |
| Durable workflows | `son-workflow` (`WorkflowEngine`, `WorkflowState`) | Persists lifecycle transitions for every multi-app task |
| Tool routing & security | `son-execution` (`ExecutionRouter`), `son-security` (`ApprovalManager`, `AuditLogger`) | Enforces HMAC-bound approval tickets and redaction |
| Browser automation | `son-browser` (`BrowserManager` CDP) | Read-only fenced DOM inspection & policy-gated `browser.navigate` |
| Windows automation | `son-windows` (`WindowsComputerUse`, `WindowManager`, `UiaClient`, `SafeFilesystem`) | Window enumeration, UIA tree inspection, `enter_text`, `read_visible_text`, `launch_application` |
| Memory | `son-memory` (`MemoryManager::remember_fact`) | Stores compact verified multi-app task outcomes |
| Desktop UI | `SON.Desktop` (WPF .NET 8, `LiveComputerView`, `LiveComputerViewModel`) | Adds `Multi-App Computer Use (V8.4)` card with `DynamicResource` Dark/Light styling |
| IPC | Named Pipe JSON framing (`son-ipc`) | Extends existing `computer.*` dispatch route cleanly |

## 4. Gaps Identified Before V8.4

1. No unified supported-app classifier separating Chromium browsers, File Explorer, Notepad, SON Desktop, and unsupported windows.
2. No unexpected modal/save-changes/error dialog guard (`#32770`, `ContentDialog`, confirmation button pairs) before consequential UI input.
3. No durable multi-app task checkpoint table inside `live_sessions.db` with crash-restart `recovery_required` reconciliation and in-memory payload isolation.
4. No cross-app workflow IPC verbs (`computer.plan_multi_app`, `computer.resolve_multi_app_approval`, `computer.detect_dialogs`, `computer.multi_app_status`, `computer.recover_multi_app`, `computer.cancel_multi_app`).
5. No pinned-HWND closure guard preventing fallback into unrelated open documents of the same application.
6. Windows 11 Notepad UIA `ValuePattern` strips `\r`/`\n` during readback, causing false verification failures on multi-line entries in `son-windows::computer_use::enter_text`.
