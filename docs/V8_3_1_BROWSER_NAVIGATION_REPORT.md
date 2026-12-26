# SON V8.3.1 — Policy-Gated Browser Navigation Report

**Milestone:** Final Prototype Acceptance & Browser Computer-Use Integration  
**Date:** 2026-12-27  
**Branch / HEAD:** `rustification` @ `0f191f7`

## 1. Root Cause of V8.3 `about:blank` Fallback
Auditing `crates/son-ipc/src/computer_use_handlers.rs` confirmed that only `browser.create_session`, `browser.close_session`, `browser.list_sessions`, `browser.list_tabs`, `browser.inspect_tab`, and `browser.get_status` were exposed over Named Pipe IPC — even though `BrowserManager::navigate` already existed in `crates/son-browser/src/manager.rs`. Consequently, headless sessions created via `browser.create_session` remained on `about:blank` with empty DOM text, triggering `desktop_observation_fallback` during V8.3 E2E.

## 2. Implementation (`browser.navigate` Over Existing Architecture)
Added `"browser.navigate"` directly inside `dispatch_computer_use_action` ([computer_use_handlers.rs](file:///C:/AI/SON/crates/son-ipc/src/computer_use_handlers.rs)) — zero second browser engine:
- **Authorization & Kill Switch:** Runs `resolve_authorized_actor(orch, payload)` and rejects immediately if `orch.live.is_kill_switch_engaged()`.
- **Input Bounds:** Validates `session_id` (`<= 128`), optional `tab_id` (`<= 128`), required `url` (`<= 2048`), and `timeout_secs` clamped to `3.0..=60.0` (default `15.0`).
- **Policy Reuse (`BrowserManager::navigate` → `BrowserNetworkPolicy`):**
  - Enforces `http`/`https`-only schemes (rejects `file:`, `javascript:`, `data:`, `chrome:`, `edge:`, `about:`, `ftp:`, etc.).
  - Rejects malformed URLs, embedded credentials, unallowlisted loopback/private/link-local/IMDS IPs (`169.254.169.254`, IPv4-mapped IPv6), and DNS-rebinding private resolutions.
  - Pre-connect Fetch interceptor + post-load `validate_redirect` block unexpected cross-domain or SSRF redirects and reset tab to `about:blank`.
  - Requires exact `host:port` entry in `allowed_local_origins` (e.g. `127.0.0.1:49887`) for local test pages.
  - Preserves CAPTCHA/MFA detection (`BrowserError::CaptchaOrMfaRequired`).
- **Cancellation & Timeout:** Races navigation against `orch.live.session_cancel_token().cancelled()` and `tokio::time::timeout`.
- **Redaction & Audit:** Scrubs secrets from `title` and `visible_text_wrapped` via `redact_secrets_str`, logs `BROWSER_NAVIGATED` / `BROWSER_NAVIGATE_BLOCKED_OR_FAILED` with `sanitize_url_for_audit` (strips query/fragment).
- **Structured Result:** Returns `status`, `correlation_id`, `session_id`, `tab_id`, `requested_url`, `final_url`, `title`, `nav_ms`, `prompt_injection_detected`, `injection_rules`, and `observation`.

## 3. Strict CDP Guard in `live.plan_workflow`
Updated `execute_live_plan_workflow` ([live_handlers.rs](file:///C:/AI/SON/crates/son-ipc/src/live_handlers.rs)):
- Explicitly rejects `about:blank` or empty CDP pages when summarizing browser tabs.
- Added `require_browser_cdp: bool` (fails hard with `ERROR` instead of silently falling back to `desktop_observation_fallback`).
- Stripped Windows `\\?\` extended-length display prefix from `proposed_path` and `artifact.path` for clean UX while keeping full canonical `SafeFilesystem::validate_path` validation.
- Included extracted link list (up to 10 links), `browser_url`, `cdp_extract_ms`, and `extracted_chars` in the response payload.

## 4. Measured Live Result
- Real Chrome (`brsess_...`) navigated to `http://127.0.0.1:49887/portal` in **`75.2 ms`** (E2E) / **`121 ms`** (from WPF UI), returning exact `final_url`, title `"SON V8.3.1 Test Portal"`, and `prompt_injection_detected: true`.
