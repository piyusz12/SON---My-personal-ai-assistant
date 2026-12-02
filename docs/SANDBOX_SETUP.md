# SON V3 — Code Execution Sandbox Setup Guide

## Fail-Closed Zero-Trust Policy

`E2BSandboxClient` (`crates/son-execution/src/e2b.rs`) permanently enforces `allow_host_fallback = false`.

When `E2B_API_KEY` is absent:
- Code execution via `code_exec` returns an explicit error (`"E2B sandbox unavailable (E2B_API_KEY not set). Host execution fallback is strictly disabled by security policy."`).
- **No host PowerShell or local Python fallback ever runs.**
- A `SANDBOX_EXECUTION_BLOCKED_OR_FAILED` audit entry is logged automatically to `SecurityAuditLogger`.

## Provisioning E2B MicroVM Sandbox

1. Obtain an API key from `https://e2b.dev`.
2. Export it securely in your Windows user environment (never place plaintext keys in `config/son.toml`, which actively rejects secret keys at startup):

```powershell
[Environment]::SetEnvironmentVariable("E2B_API_KEY", "e2b_...", "User")
```

3. Restart `SON.Desktop.exe` / `son-backend.exe` so the process inherits `E2B_API_KEY`.
4. Use the **Code** workspace or `code_exec` IPC action cleanly; sandboxes are deleted immediately after each command run.
