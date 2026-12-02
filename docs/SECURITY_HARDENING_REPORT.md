# SON V3 — Security Hardening Report (Final Audit)

## Summary of Implemented Security Controls & Fixes

1. **Unified IPC Authentication Across All Transports (`crates/son-ipc`):**
   - **Named Pipe (`named_pipe.rs`):** Enforces `MAX_CONCURRENT_PIPE_CLIENTS = 32` semaphore and per-connection `authenticated` handshake state rejecting pre-handshake actions with `UNAUTHORIZED` when `SON_IPC_TOKEN` is set.
   - **HTTP Loopback API (`http_api.rs`):** Added `DefaultBodyLimit::max(10 MiB)` (`MAX_HTTP_IPC_BYTES`) and `SON_IPC_TOKEN` verification via constant-time `subtle::ConstantTimeEq` (`Authorization: Bearer` / `X-Son-Token` / handshake token) returning HTTP `401 Unauthorized` when missing or invalid (verified by `tests/ipc/ipc_transport_tests.rs`).
   - **WebSocket Gateway (`websocket.rs`):** Added `MAX_CONCURRENT_WS_CLIENTS = 32` semaphore, `10 MiB` frame size bound, and per-connection `authenticated` handshake enforcement gating both EventBus broadcasts and action dispatch.
   - **Ephemeral Token Provisioning (`BackendProcessManager.cs`):** WPF spawns `son-backend.exe` with a fresh 128-bit hex `SON_IPC_TOKEN` per launch (`UseShellExecute = false`).

2. **Session Isolation & Replay Defense (`crates/son-security`):**
   - `SessionManager::ensure_session` enforces user identity binding, revocation, and TTL via `validate_session`.
   - `ApprovalManager` binds HMAC-SHA256 tokens to canonical argument hashes and consumes one-time approval IDs atomically.

3. **Fail-Closed Sandbox & Audit Logging (`crates/son-execution`, `crates/son-ipc`):**
   - `E2BSandboxClient` keeps `allow_host_fallback = false` permanently; missing `E2B_API_KEY` rejects execution safely and records `SANDBOX_EXECUTION_BLOCKED_OR_FAILED` into `AuditLogger` without falling back to host PowerShell.

4. **Prompt Injection & Hardware Privacy Guards (`crates/son-vision`, `crates/son-mcp`, `crates/son-windows`):**
   - Vision VQA, WinRT OCR (`native_winrt_ocr`), and MCP tool outputs wrap data inside `<untrusted_external_content ... risk_notice="SECURITY BOUNDARY: ...">`.
   - Camera privacy defaults to `Disabled` (`PrivacyMode::Disabled`), requires explicit toggle (`CAMERA_PRIVACY_CHANGED` audit logged), and blocks unpermitted capture (`CameraError::PrivacyDisabled`).
   - Screen capture refuses black/empty frames (`InputError::CaptureFailed` + WPF `ScreenCaptureService.cs` null return on `BitBlt == false`).
   - Memory-safe Rust `#![forbid(unsafe_code)]` enforced everywhere outside `crates/son-windows` Win32/COM wrappers.
