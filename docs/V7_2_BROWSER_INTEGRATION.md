# SON V7.2 — Authorized Browser Navigation Integration Audit

**Date:** 2026-12-26  
**Inspected Files:** `crates/son-core/src/computer_use_tools.rs`, `crates/son-ipc/src/computer_use_handlers.rs`, `crates/son-browser/src/manager.rs`, `crates/son-browser/src/policy.rs`

## 1. Architectural Determination: Intended Security Boundary

- `browser.navigate` **IS already implemented and registered** inside `crates/son-core/src/computer_use_tools.rs:117` with **`RiskTier::Medium`**, accepting `session_id`, `url`, and optional `tab_id`.
- `computer_use_handlers.rs` intentionally does **not** expose a raw unmediated `browser.navigate` IPC endpoint. Instead, any Live Computer session (`live.submit_task`) routes through `HostAgent` → `SonOrchestrator` → `ExecutionRouter` → `PolicyEngine` → `BrowserManager::navigate`.
- **Decision:** Preserve this security boundary verbatim — do **not** bypass `PolicyEngine`, SSRF validation, domain allowlists, or redirect revalidation.

## 2. End-to-End Capabilities Verified (No Duplication)

| Step | Evidence | Status |
|---|---|---|
| Browser discovery | `chrome.exe` & `msedge.exe` discovered automatically | **PASS** |
| CDP connection | Headless Chromium launched & closed cleanly across `v71_hardware_e2e` and `4/4` Kill Switch trials | **PASS** |
| Public navigation (`https://doc.rust-lang.org/`) | `v71_hardware_e2e::v71_scenario_b_browser_cdp_rust_docs_navigation` | **PASS** (`1.60 s` suite) |
| DOM inspection & screenshot | Verified `"rust"` in title/DOM + PNG screenshot `> 1,000 B` | **PASS** |
| SSRF protection | `http://127.0.0.1:<port>/` rejected cleanly without exact `host:port` entry in `allowed_local_origins` | **PASS** |
| Prompt-injection isolation | Local HTML injection page flagged `prompt_injection_detected=true`, wrapped in untrusted delimiters, `pending_approvals=0` | **PASS** |
| Kill Switch shutdown | `4/4` active Chromium CDP sessions terminated cleanly (`backend_med=73.40 ms`, `rtt_p95=90.73 ms`) | **PASS** |
