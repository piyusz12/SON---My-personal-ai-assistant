# Application Security QA Test Results (Phase 10)

- **Status:** **PASS (with live cloud & external OAuth vendor scopes exercised via mock servers)**

## 1. Secrets & Credential Storage Verification

- **Source Secret Scan:** Scanned `SON.Desktop/**/*.cs`, `crates/*/src/*.rs`, `python/workers/**/*.py` for plaintext API key patterns (`sk-...`, `AIza...`, `ghp_...`, `xoxb-...`). The only 4 hits were intentional synthetic strings inside secret-redaction unit tests (`executor.rs:323`, `audit.rs:279`, `validator.rs:145`, `diagnostics.rs:610`).
- **DPAPI Secret Vault (`crates/son-windows/src/dpapi.rs`, `son-providers`, `son-connectors`):** Verified encrypted at-rest storage (`credentials_vault`), zero plaintext persistence in `providers.json` / `son.toml` / logs, plaintext buffer zeroization on errors (`plain.fill(0)`), and secret redaction across tool outcomes and telemetry bundles.

## 2. Authorization, Approval Replay & Taint Protection

- **Adversarial Security Suite (`tests/security/security_hardening_tests.rs`):** Verified approval missing/expired/altered-argument rejection, HMAC token tampering rejection, unauthenticated Named Pipe rejection, and `SecurityPolicyEngine` boundaries.
- **Bound Connector Ledger (`crates/son-connectors/src/ledger.rs`):** Enforced canonical argument hashing stripped of `_approval_id` / `_bound_*` / `idempotency_key`, target binding, and fail-closed `AskEveryTime` dispatch when `_approval_id` is absent (`son-connectors/src/lib.rs`).
- **Workflow & Prompt Injection Defense (`crates/son-workflow/src/engine.rs`, `crates/son-tools/src/web.rs`, `crates/son-browser`):**
  - Blocked tainted external outputs from flowing into sensitive sink parameters in workflow templates while preserving clean report templates.
  - Wrapped `web.rs` external fetches (`wrap_untrusted_content`) and enforced `Policy::none()` redirect validation + IPv6 SSRF checks (`to_ipv4_mapped`, Teredo, 6to4, loopback/link-local blocks).
  - Defaulted `BrowserCredentialBroker` `require_https` to `true` and removed wildcard subdomain matching in favor of exact `host[:port]` origin binding.
  - Hardened `son-windows/src/shell.rs` (restricted non-`SystemRoot` binaries, blocked `-ec`/`-e`/`iwr`/`irm`, fail-closed `WinJobObject` child termination).
- **Hardening Wave (Post-`5f2e572`, BUG-QA-008 through BUG-QA-014):**
  - **IPC DNS-Rebinding, CSRF/CSWSH & Remote Pipe Defense (`son-ipc`):** `validate_local_http_headers` enforces loopback `Host` (`127.0.0.1`, `localhost`, `[::1]`, `::1`) and rejects non-loopback `Origin` headers (`403 FORBIDDEN`) on `GET /health`, `POST /ipc`, and WebSocket `accept_hdr_async`; HTTP sets `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`; Windows Named Pipe sets `reject_remote_clients(true)` (`PIPE_REJECT_REMOTE_CLIENTS`). Verified by `qa_http_and_websocket_block_dns_rebinding_and_cross_origin_csrf`.
  - **Redirect & TLS Enforcement (`son-providers`, `son-models`, `son-connectors`):** Disabled HTTP auto-redirects (`reqwest::redirect::Policy::none()`) on AI providers, `OllamaClient`, connectors, and OAuth clients; enforced `https://` for non-loopback cloud provider `base_url`s (`rejects_plaintext_http_for_remote_cloud_provider_urls`).
  - **Windows Filesystem & Zip Bomb Defense (`son-windows/src/filesystem.rs`):** Blocked UNC network paths (`\\server\share`, `//server/share`), Win32 device paths (`\\.\...`), NTFS ADS (`:`), reserved DOS names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`), archive symlinks, >`4096` ZIP entries, and >`256 MiB` uncompressed ZIP data; switched `compress_folder` to streaming `std::io::copy`.
  - **Telemetry & Desktop `ShellExecute` Hardening:** Consolidated `son-telemetry` token/query-param scrubbing (`xoxb-`/`xoxp-`/`xoxa-`, `ntn_`, `github_pat_`, `hf_`, `key`/`code`/`api_key`/`access_token`/`refresh_token`/`client_secret`), gated `ConnectorsViewModel` OAuth browser launches via `IsSafeAuthorizeUri` (`Test62`), validated `ModelsViewModel` Python doc paths, and hardened `NamedPipeIpcClient`/`BackendProcessManager` lifecycle handling.
