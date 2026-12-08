# SON V5.1 Managed Python Runtime End-to-End Integration (`PYTHON_RUNTIME_E2E.md`)

**Milestone:** SON V5.1 Phase 5  
**Status:** Verified End-to-End (WPF -> IPC -> Rust SecurityPolicyEngine/ExecutionRouter -> Job-Object Python Subprocess -> Schema Validation -> Audit)

---

## 1. End-to-End Execution Pipeline

1. **WPF Initiation (`SON.Desktop/ViewModels/FilesViewModel.cs`, `Views/FilesView.xaml`):**
   - `FilesViewModel.ExtractWithDocumentWorkerAsync` invokes `IIpcClient.InvokePythonWorkerAsync("document_worker", "extract_structured_summary", ...)` on the selected local file via `"Extract (Python Worker)"` in `FilesView`.
2. **Rust Security & Orchestration Gate (`crates/son-ipc/src/python_handlers.rs`, `crates/son-core/src/orchestrator.rs`):**
   - `python.worker.invoke` binds a verified `SecurityContext` (`usr_primary`, `"desktop"`) and delegates strictly to `ExecutionRouter::route("py.document_worker.extract_structured_summary", ...)`.
   - `ActionExecutor` validates argument schema and enforces `SecurityPolicyEngine::evaluate_action`.
3. **Sandboxed Process Containment (`crates/son-python-runtime/src/manager.rs`, `worker.rs`, `manifest.rs`):**
   - Strips inherited parent environment secrets (`apply_clean_python_env`).
   - Attaches child process to a Windows Job Object (`WinJobObject`) enforcing memory cap (`512 MB` for `document_worker`) and kill-on-close.
   - Enforces manifest `allowed_roots`, `allowed_file_formats`, `allow_network: false`, `allow_subprocess: false`, and `allow_arbitrary_code: false`.
   - Validates length-prefixed JSON protocol responses against `worker_manifest.json` limits (`max_input_bytes`, `max_output_bytes`).

---

## 2. Empirical Measurements & Security Test Results

- **Real Python Worker E2E Test (`cargo test -p son-ipc --lib python_handlers`):**
  - Cold startup + first document extraction (`document_worker.extract_structured_summary` on real `.md` workspace file via real `python/.venv`): **`359.9 ms`** total cold execution latency, **`24.0 MB`** peak RSS (`pid=19596`), verified `64`-hex SHA-256 output in final post-edit workspace test run.
  - Security boundary denials confirmed cleanly (`status == "ERROR"`):
    - Host-path escape (`C:\Windows\System32\drivers\etc\hosts`) blocked BEFORE worker dispatch.
    - Arbitrary code execution attempt (`operation: "exec"`) blocked fail-closed.
- **WPF File Extraction UI Test (`dotnet test SON.Desktop.Tests -c Release`):**
  - `Test41_FilesViewModel_InvokesPythonDocumentWorker` passed (`68/68` total WPF suite).
- **Existing Python Worker Test Suite (`python/`):** Verified in full final regression pass.
