# SON V4.7 — Multi-Language Security Model

## 1. Zero-Trust Architecture
Rust (`son-security`, `son-execution`, `son-python-runtime`) retains 100% authority over authentication, `SecurityPolicyEngine`, `ApprovalManager`, `DefensiveToolRegistry`, and persistent audit logs (`security_audit.jsonl`).

## 2. Control Layers (OS-Enforced vs Cooperative)

| Layer | Mechanism | Enforcement Strength | What It Prevents |
|---|---|---|---|
| **Manifest Validation** | `validate_manifest` (`son-python-runtime/src/manifest.rs`) | Fail-closed Rust | `allow_arbitrary_code = true`, entrypoint path traversal (`..`), non-`.py` scripts, oversized frame/RAM budgets |
| **Environment Sanitization** | `cmd.env_clear()` + explicit minimal allowlist (`SYSTEMROOT`, `TEMP`, `TMP`, venv `PATH`) + Python `-I -B` | OS Process Env | Leaks of `SON_IPC_TOKEN`, `E2B_API_KEY`, HMAC secrets, user `PYTHONPATH`, and site-packages poisoning |
| **Windows Job Object** | `WinJobObject` (`crates/son-windows/src/job_object.rs`) | **Win32 Kernel** | Orphaned child trees (`KILL_ON_JOB_CLOSE`), memory exhaustion (`JobMemoryLimit`), child shell spawning (`ActiveProcessLimit = 1` or `2` for venv launcher) |
| **Filesystem Containment** | Pre-dispatch canonical checks via `SafeFilesystem::validate_path` + worker `allowed_roots` / `allowed_write_roots` + Python `validate_path_in_roots` | Rust Pre-Gate + Worker Check | Reading `C:\Windows\System32`, parent `..` traversal, writing outside write-permitted roots, disallowed extensions |
| **Protocol & Secret Scrubbing** | 4-byte BE length-prefixed stdin/stdout, `sys.stdout -> sys.stderr`, secret pattern scrubbing (`scrub_sensitive_text`), `allow_exec`/`eval` blocklist | Rust IPC Framing | Arbitrary stdout corruption, oversized payload OOM, request spoofing (`request_id`/`worker_id`), model-generated code execution |
| **Network Restriction** | `SON_ALLOW_NETWORK=0` + in-process `socket.socket` / `socket.create_connection` guard | Cooperative In-Process (documented limitation) | Standard Python HTTP/socket libs opening external network connections when `allow_network = false`; OS WFP firewall rules are not claimed |

## 3. Fail-Closed Conditions
- Worker runtime missing or version outside `[3.12, 3.15)` -> `RuntimeUnavailable` / `UnsupportedPythonVersion`
- Manifest malformed or forbids invariant -> rejected at startup & recorded in diagnostics
- Unknown operation, missing required args, or `__*` internal call -> `UnknownOperation` / `InvalidRequest` / `PermissionDenied`
- Worker deadline exceeded or `CancellationToken` tripped -> immediate `WinJobObject::terminate_all` + `Timeout` / `Cancelled`
- Worker response fails version/correlation/size checks -> discarded immediately as untrusted
