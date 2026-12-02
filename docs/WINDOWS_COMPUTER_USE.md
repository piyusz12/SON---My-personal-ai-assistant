# SON V4.1 — Windows Multi-Application Computer Use (`crates/son-windows`)

## 1. Execution & Routing Priority

All Windows desktop automation actions execute cleanly through [`WindowsComputerUse`](file:///C:/AI/SON/crates/son-windows/src/computer_use.rs) and [`ComputerUseRouter`](file:///C:/AI/SON/crates/son-execution/src/computer_use.rs):

1. **Adapter 1 (`NativeFileOrApi`)**: Direct native Rust filesystem/system APIs are used whenever file operations or host telemetry suffice (`son-tools` / `son-windows::SystemMonitor`).
2. **Adapter 2 (`BrowserCdp`)**: Chromium DevTools Protocol is used strictly for web tasks.
3. **Adapter 3 (`WindowsUia`)**: Windows UI Automation (`IUIAutomation`, `ElementFromHandle`, `InvokePattern`, `TogglePattern`, `SelectionItemPattern`, `ValuePattern`, `TextPattern`, `SetFocus`) handles structured local desktop controls.
4. **Adapter 4 (`WindowsInputOcr`)**: Window-scoped `WM_CHAR` child-edit input (`WindowManager::send_text_to_child_edit`), bounded `SendInput`, `PrintWindow(..., PW_RENDERFULLCONTENT)` / GDI capture, and `Windows.Media.Ocr` run ONLY as explicit fallbacks when UIA patterns are unsupported.

## 2. Core Capabilities (`WindowsComputerUse`)

- **Dynamic Application Probe**: `probe_installed_applications` checks executable availability (`notepad`, `explorer`, `calc`, `vscode`, etc.) on the live system rather than hardcoding static desktop layouts.
- **Window Enumeration & Focus**: `list_windows`, `inspect_window`, `activate_window` (uses `SetForegroundWindow` with UIA `SetFocus` fallback).
- **Verified Element & Text Actions**:
  - `click_element`: Resolves by `AutomationId` or element `Name`; invokes UIA patterns first or falls back to bounding-box center click.
  - `enter_text`: Uses UIA `ValuePattern` or `WindowManager::send_text_to_child_edit` (`RichEditD2DPT`/`Edit` child HWND) + mandatory post-write UIA text readback (`UiaClient::read_element_text`).
  - `read_visible_text`: Reads UIA `TextPattern` / `ValuePattern` / `CurrentName`, falling back to offline `Windows.Media.Ocr` wrapped inside `<UNTRUSTED_CONTENT>` guards.
  - `capture_window_to_file`: Captures HWND via desktop `BitBlt` or `PrintWindow(hwnd, dc, PRINT_WINDOW_FLAGS(2))` in non-composited/restricted desktop sessions, validating non-black frames before writing JPEG bytes.
- **Safety Boundaries**: `launch_application` enforces an explicit allowlist of desktop executables (`notepad`, `explorer`, `calc`, `code`, etc.), rejecting arbitrary executables with `ComputerUseError::PermissionDenied`.
