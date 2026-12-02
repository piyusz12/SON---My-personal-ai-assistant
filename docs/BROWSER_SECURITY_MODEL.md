# SON V4.1 — Browser & Computer-Use Security Model

## 1. Profile, Cookie & Secret Isolation

- **Zero Imported Browser State**: [`BrowserManager`](file:///C:/AI/SON/crates/son-browser/src/manager.rs) never copies, reads, or imports Chrome/Edge/Brave default profiles (`%LOCALAPPDATA%\Google\Chrome\User Data`), saved passwords, cookies, autofill, or installed extensions.
- **Per-Session Ephemeral Sandboxes**: Each automation session runs inside `<data_dir>/browser_profiles/<session_id>` with `--no-first-run`, `--no-default-browser-check`, and `--disable-extensions`. Closing an ephemeral session with `clear_profile_data = true` removes its isolated profile directory.
- **No Credential Exposure Over IPC**: [`crates/son-ipc/src/computer_use_handlers.rs`](file:///C:/AI/SON/crates/son-ipc/src/computer_use_handlers.rs) only exposes metadata (`session_id`, `browser_kind`, URLs, wrapped redacted page text, window titles, sanitized JPEG paths). IPC tokens and browser storage are excluded from serialization.

## 2. Network, SSRF & Redirect Defenses

Implemented in [`BrowserNetworkPolicy`](file:///C:/AI/SON/crates/son-browser/src/policy.rs) and enforced at both Rust navigation and Chromium CDP `Fetch.enable` (`requestStage: "Request"`):

- **Blocked Schemes**: Rejects `file://`, `javascript:`, `data:`, `chrome://`, `edge://`, `about:config`, and embedded URL credentials (`user:pass@host`).
- **Blocked Internal/Private Targets**: Blocks `localhost`, `.local`, `.internal`, loopback (`127.0.0.0/8`, `::1`), RFC1918 private ranges (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), CGNAT (`100.64.0.0/10`), link-local / cloud metadata (`169.254.169.254`), and IPv4-mapped IPv6 addresses (`::ffff:127.0.0.1`) unless an exact `host:port` is explicitly whitelisted in `allowed_local_origins`.
- **Pre-Dial Redirect Interception**: `CdpConnection` intercepts document redirects in `Fetch.requestPaused` and calls `Fetch.failRequest(AccessDenied)` before Chromium connects to disallowed hosts or unapproved cross-domain targets.

## 3. Human Gates, Uploads & Downloads

- **CAPTCHA / MFA Gate**: `detect_captcha_or_mfa_indicators` flags reCAPTCHA, hCaptcha, Cloudflare Turnstile, 2FA/OTP prompts, and `"verify you are human"` challenges; SON pauses/halts cleanly without attempting bypasses.
- **High-Risk Policy Gating** ([`crates/son-security/src/policy.rs`](file:///C:/AI/SON/crates/son-security/src/policy.rs)):
  - `browser.upload`, `confirm_whatsapp_draft`, and `browser.click` with `is_form_submit: true` classify as `RiskTier::High` and require explicit workflow human approval bound to cryptographic HMAC arguments hash.
  - Sensitive files (`.env`, `.ssh`, private keys, `son_workflows.db`) are rejected outright by `validate_upload_target`.
- **Download Sandbox**: `download_safely` enforces `50 MiB` cap, re-validates redirects, blocks PE/executable extensions (`.exe`, `.msi`, `.ps1`, `.bat`, `.cmd`, `.vbs`, `.dll`, `.scr`, etc.), never auto-opens downloads, and logs SHA-256 digests to [`SecurityAuditLogger`](file:///C:/AI/SON/crates/son-security/src/audit.rs).
