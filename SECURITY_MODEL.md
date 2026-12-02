# SON V3 — Security Model

See [docs/SECURITY_MIGRATION_REPORT.md](docs/SECURITY_MIGRATION_REPORT.md) for the verified post-rustification security implementation:

- Workspace-wide `#![forbid(unsafe_code)]` (Win32 FFI narrowly encapsulated in `crates/son-windows`)
- Constant-time `SON_IPC_TOKEN` Named Pipe handshake verification via `subtle::ConstantTimeEq`
- Ephemeral CSPRNG-keyed HMAC-SHA256 single-use HITL approval tickets (`son-security::ApprovalManager`)
- Secret-redacting append-only JSONL audit logging (`logs/security_audit.jsonl`)
- Fail-closed `E2BSandboxClient` (`allow_host_fallback` permanently forbidden)
- SSRF prevention & `<untrusted_external_content>` fencing across Web, Vision, and MCP tool outputs
- Sanitized child environment (`SAFE_CHILD_ENV_VARS`) for MCP stdio processes & `MAX_SCHEMA_DEPTH = 5`
