# SON V4.1 — Browser Automation (`crates/son-browser`)

## 1. Engine Architecture

SON V4.1 implements native Rust Chromium DevTools Protocol (CDP) automation directly inside [`crates/son-browser`](file:///C:/AI/SON/crates/son-browser/Cargo.toml), eliminating Python Playwright dependencies and external driver runtimes.

- **Dynamic Browser Discovery** ([`discovery.rs`](file:///C:/AI/SON/crates/son-browser/src/discovery.rs)): Probes actually installed Chromium-based executables (`chrome.exe`, `msedge.exe`, `brave.exe`) on Windows without assuming paths exist (`detect_installed_browsers`, `select_preferred_browser`).
- **CDP Loopback Control** ([`cdp.rs`](file:///C:/AI/SON/crates/son-browser/src/cdp.rs)): Queries Chromium's `/json/version` and `/json/list` HTTP endpoints and maintains an asynchronous `tokio-tungstenite` WebSocket transport (`CdpConnection`).
- **Lifecycle & State Management** ([`manager.rs`](file:///C:/AI/SON/crates/son-browser/src/manager.rs)): `BrowserManager` enforces bounded concurrent sessions (`MAX_BROWSER_SESSIONS = 2`), bounded tabs per session (`MAX_TABS_PER_SESSION = 6`), isolated user-data directories (`<data_dir>/browser_profiles/<session_id>`), crash state detection (`SessionState::Crashed`), `recover_session`, and automatic process cleanup (`close_all_sessions` wired into `son-backend` shutdown).

## 2. Browser Capabilities

- **Session & Tab Operations**: `launch_session`, `list_sessions`, `list_tabs`, `new_tab`, `switch_tab`, `close_tab`, `close_session`, `recover_session`, `close_all_sessions`.
- **Navigation & History**: `navigate` (with pre-navigation policy check and CDP `Fetch.enable` redirect gate), `go_back`, `go_forward`, `refresh`.
- **Structured Page Observation (`PageObservation`)**: `inspect_page` extracts page title, URL, wrapped untrusted DOM text (`MAX_DOM_TEXT_CHARS = 16_000`), prompt-injection detection flags, structured interactive elements (`buttons`, `links`, `inputs`, `selects`), `visible_errors`, Accessibility (`AX`) node counts, and `captcha_or_mfa_detected` gates.
- **Verified Interactions (`BrowserActionVerification`)**: `click` (optional `is_form_submit`), `fill` (DOM `.value` readback verification), `select_option` (selected value readback verification), `scroll` (scroll offset verification), `press_key`, and `capture_screenshot` (retained cap `MAX_RETAINED_SCREENSHOTS = 8`).
- **Sandboxed File Transfers** ([`transfers.rs`](file:///C:/AI/SON/crates/son-browser/src/transfers.rs)):
  - `download_file` enforces preflight URL validation, redirect re-validation, `50 MiB` (`DEFAULT_MAX_DOWNLOAD_BYTES`) streaming cap, executable extension denial (`DANGEROUS_EXECUTABLE_EXTENSIONS`), unique safe filename resolution inside `<data_dir>/downloads/<session_id>`, SHA-256 verification, and optional Windows Defender `MpCmdRun.exe` scan.
  - `upload_file` calls `validate_upload_target` to reject sensitive user files (`.env`, `.ssh`, private keys, SQLite databases) before attaching files to an explicit `<input type="file">`.
