# SON V6.0 Secure Browser & Credential Broker Architecture

## Overview

`son-browser` ([manager.rs](file:///C:/AI/SON/crates/son-browser/src/manager.rs), [credentials.rs](file:///C:/AI/SON/crates/son-browser/src/credentials.rs)) pairs isolated Chromium CDP sessions with Windows kernel Job Object containment, a dedicated persistent profile registry, and a DPAPI-encrypted Credential Broker.

---

## Core Controls

1. **Dedicated Persistent Browser Profiles (`PersistentProfileRegistry`)**
   - Tracks named persistent Chromium `--user-data-dir` directories strictly under `<data_dir>/browser_profiles/persistent/` in `persistent_registry.json`.
   - Never imports the operator's personal browser cookies, saved passwords, or third-party extensions.

2. **Origin-Bound DPAPI Credential Broker (`BrowserCredentialBroker`)**
   - Stores credentials inside Windows DPAPI (`DpapiSecretVault` at `browser_secrets.dpapi`) bound to `(binding_id, origin_host, require_https)`.
   - **Zero LLM Exposure**: `BrowserManager::fill_with_credential_broker` verifies current page HTTPS origin against the binding AND requires explicit operator confirmation, decrypting the password strictly inside Rust memory right at the CDP DOM `.fill(...)` call and redacting the value (`[REDACTED_CREDENTIAL]`) in verification results and `SecurityAuditLogger`.

3. **Kernel Process-Tree Containment (`WinJobObject`)**
   - Every launched Chromium browser process tree receives a dedicated Win32 `WinJobObject` (`kill_on_job_close: true`, `memory_limit_mb: Some(2048)`), terminating child renderer/GPU processes atomically if the session closes or SON exits.
