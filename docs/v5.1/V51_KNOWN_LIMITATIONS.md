# SON V5.1 Known Limitations & Scope Disclosures (`V51_KNOWN_LIMITATIONS.md`)

**Milestone:** SON V5.1  
**Date:** 2026-12-08  

---

## 1. Honest Verification Boundaries

1. **Cloud Provider Live Tests (`OpenAI`, `Anthropic`, `Google Gemini`):**
   - `crates/son-providers/tests/live_providers.rs` was compiled and executed cleanly; however `SON_TEST_OPENAI_API_KEY`, `SON_TEST_ANTHROPIC_API_KEY`, and `SON_TEST_GEMINI_API_KEY` were not configured in the validation environment.
   - Accordingly, all three cloud live vendor tests reported **`SKIPPED`** cleanly and are not counted as verified against live third-party servers. All streaming SSE, UTF-8 framing, tool-call delta, budget, privacy redaction, and failure-injection paths for those adapters are verified against local `127.0.0.1` `axum` Tier B mock HTTP servers (`tier_b_*`).
   - Local Ollama (`http://127.0.0.1:11434`) WAS tested live and passed cleanly.

2. **Interactive Cloud OAuth Consent & Live Connector Writes:**
   - GitHub and Google Calendar OAuth flows (real ephemeral loopback TCP socket binding `127.0.0.1:0`, CSRF check, single-use state consumption, token rotation, upstream revocation HTTP call, `429 Retry-After` read retries, bound HMAC approval enforcement, and idempotency ledger) were verified end-to-end against real loopback sockets and local mock HTTP authorization/API servers.
   - Live browser consent against public `github.com` / `accounts.google.com` was not executed due to absent OAuth client credentials in the workspace environment.

3. **Authenticode Binary Signing Status:**
   - `dist/SON-V5.1-Release/son-backend.exe`, `dist/SON-V5.1-Release/SON.Desktop.exe`, `dist/SON-V5.1-Setup-x64.exe`, and `dist/SON-V5.1-Portable-x64.zip` are **unsigned developer release builds**. Production distribution requires EV/OV Authenticode code signing (`signtool.exe`) prior to external release so Windows SmartScreen checks trust the binaries.

4. **GUI Installer Interactive Install / Uninstall Execution:**
   - Inno Setup compilation (`ISCC.exe 6.7.3` producing `SON-V5.1-Setup-x64.exe`) and `son-backend.exe --check-config` succeeded cleanly, and `installer/SON_V5.iss` upgrade/uninstall preservation rules (`uninsneveruninstall` on `%LOCALAPPDATA%\SON`) were verified by script inspection plus automated Rust storage/migration tests (`crates/son-profiles/src/migration.rs`).
   - Running an interactive `SON-V5.1-Setup-x64.exe` install/uninstall cycle against the developer workstation's `%LOCALAPPDATA%\SON` registry/installation state was skipped to preserve existing user workstation state cleanly.

5. **Scoped Shared Runtime Engines:**
   - Core V5 user-facing domains (profiles, DPAPI credentials, memory/vector SQLite databases, provider configs/usage ledgers, connector configs/execution ledgers, skills, and WPF conversations) are strictly partitioned under `profiles/<id>/`. Legacy lower-level workflow/automation/audit databases (`son_workflows.db`, `son_automations.db`, `security_audit.jsonl`) remain anchored at `config.paths` and continue serving single-host background runtime coordination.
