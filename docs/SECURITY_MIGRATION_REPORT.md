# SON V3 — Security Migration Report

Every defensive invariant from Python `SECURITY_MODEL.md` was preserved and strengthened at compile time in Rust:

1. **Memory Safety & `unsafe` Isolation**: Workspace-wide `#![forbid(unsafe_code)]`; Win32 FFI is isolated solely inside `crates/son-windows` with documented safety invariants. Zero `unwrap_used` or `panic` warnings allowed under Clippy `-D warnings`.
2. **IPC Authentication & Serialization**: `son-ipc` uses constant-time `subtle::ConstantTimeEq` verification against `SON_IPC_TOKEN` during Named Pipe handshakes and strictly enforces the 10 MiB frame cap.
3. **Human-in-the-Loop Cryptographic Approvals**: `son-security::ApprovalManager` issues ephemeral CSPRNG-keyed single-use HMAC-SHA256 tickets bound to `(approval_id, tool_name, args_hash, user_id, session_id)` with TTL expiration and replay prevention.
4. **C# ViewModel De-Privileging**: Direct `powershell.exe` spawning inside WPF `AutomationViewModel`, `TasksViewModel`, and `CodeViewModel` was eliminated; desktop actions now flow through `IIpcClient` -> `HostAgent` -> `SecurityPolicyEngine` -> `ControlledShellRunner`.
5. **MCP & Web Isolation**: SSRF private/loopback/IMDS blocking in `son-tools::web`, `SAFE_CHILD_ENV_VARS` allowlisted environment clearing in `son-mcp` stdio spawns, JSON Schema depth cap (`<= 5`), and `<untrusted_external_content>` prompt-injection fencing.
6. **Fail-Closed Sandbox**: `E2BSandboxClient` refuses `allow_host_fallback = true` unconditionally and blocks local host shell fallback when E2B is unconfigured.
7. **WhatsApp Safety**: `https://wa.me/<digits>?text=<urlencoded>` allowlist + mandatory confirmation state machine; never auto-sends messages.
