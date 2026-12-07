# SON V4.7 — Multi-Language Security Audit Report (Phase 15)

**Scope:** `crates/son-windows/src/job_object.rs`, `crates/son-python-runtime/`, `crates/son-core`, `crates/son-ipc`, `crates/son-workflow`, `SON.Desktop/`, and `python/`  
**Status:** Verified with zero `unsafe` code outside `crates/son-windows`

---

## 1. Audited Attack Surfaces & Mitigations

1. **Parent Credential Inheritance (`SON_IPC_TOKEN`, API Keys, Approval Secrets):**
   - *Verified:* `LiveWorkerProcess::spawn_and_handshake` uses `std::process::Command::env_clear()` and injects only Windows base dirs, scoped worker temp dir, and protocol env flags. Tested explicitly in `runtime_scenarios::scenarios_12_to_18...` (`has_ipc_token == false`, `has_e2b_key == false`).
2. **Process Escape & Zombie Workers:**
   - *Verified:* `WinJobObject` attaches `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, `JOB_OBJECT_LIMIT_JOB_MEMORY`, and `JOB_OBJECT_LIMIT_ACTIVE_PROCESS` immediately upon child spawn, validated directly against Windows kernel queries in `son-windows::job_object::tests`.
3. **Filesystem Traversal & Archive Expansion Attacks:**
   - *Verified:* Rust canonicalizes `\\?\` paths cleanly, strips parent traversal (`..`), and enforces `SafeFilesystem::validate_path` plus manifest `allowed_roots`, `allowed_write_roots`, and `allowed_file_formats` **before** sending any request to Python. `document_worker` independently enforces 10 MiB max file size, 250 max archive entries, 24 MiB max uncompressed DOCX size, 60x ratio cap, and blocks Zip-Slip paths.
4. **LLM-Generated Arbitrary Code Execution:**
   - *Verified:* Manifest validation rejects `allow_arbitrary_code = true`; `PythonRuntimeManager::invoke` rejects `eval`, `exec`, `run_python`, `execute_python`, `arbitrary_code`, and `__*` meta operations fail-closed before touching worker locks.
5. **Network Access Control Honesty:**
   - *Verified & Caveated:* Standard Python sockets (`socket.socket`, `socket.create_connection`) fail closed cleanly (`WorkerPermissionError`) when `allow_network = false` (`test_network_block...` & `scenarios_12_to_18...`). **Residual limitation:** Because Windows Filtering Platform (WFP) rules are not installed for unprivileged processes, a native C extension bypassing Python's `socket` module would not be stopped by a kernel firewall unless `allow_subprocess = false` + Job Object containment prevents sub-shells.
6. **Untrusted Worker Output & Auditability:**
   - *Verified:* `validate_worker_response` verifies `protocol_version`, `worker_id`, `request_id`, and `max_output_bytes`. Every invocation, control command, and failure emits `PYTHON_WORKER_*` events to `security_audit.jsonl` with secrets redacted.
7. **WPF Presentation Isolation:**
   - *Verified:* `SON.Desktop` contains zero `Process.Start("python...")` calls; `ModelsViewModel` interacts solely with `IIpcClient` -> Named Pipe `python.*` handlers, and support bundles in `diagnostics.rs` export only non-secret Python runtime metadata.
