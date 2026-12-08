# Milestone 11 — Security, Containment & Hardening (`M11_SECURITY_AND_HARDENING`)

**Status:** Complete & Verified

## Hardened Controls Verified

1. **Zero Unsafe Code & Strict Clippy Enforcement**: Workspace compiles with `#![forbid(unsafe_code)]` across non-Win32 crates (`son-windows` encapsulates kernel Win32/DPAPI FFI cleanly) and passes `cargo clippy --workspace --all-targets -- -D warnings`.
2. **Win32 `WinJobObject` Containment**: Applied to Python extension workers, Chromium browser trees (2048 MiB, `KILL_ON_JOB_CLOSE`), `ControlledShellRunner` (1024 MiB, max 4 procs), and `MCPManager` stdio servers (512 MiB, max 4 procs).
3. **DPAPI Secret Isolation**: AI provider keys, external connector OAuth/Bearer tokens, and `BrowserCredentialBroker` website passwords are encrypted via Win32 `CryptProtectData` and redacted before prompt construction, logs, and UI DTOs.
4. **End-to-End Approval Integrity**: `ActionExecutor` forwards verified `approval_id`s cleanly into `ConnectorExecutionLedger`; tampered arguments and missing/expired approvals fail closed.
5. **Skill Static Governance**: Dynamic skill proposals block dangerous Python primitives (`eval`, `exec`, `subprocess`, `os.system`, `ctypes`, `socket`) and wildcard permissions, requiring explicit approval before activation.
