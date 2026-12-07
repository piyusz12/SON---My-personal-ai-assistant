# SON V4.7 — Managed Python Worker Runtime (`crates/son-python-runtime`)

## 1. Crate Location & Responsibilities
Implemented in [lib.rs](file:///C:/AI/SON/crates/son-python-runtime/src/lib.rs) under `[workspace.lints.rust] unsafe_code = "forbid"`:
- [runtime_discovery.rs](file:///C:/AI/SON/crates/son-python-runtime/src/runtime_discovery.rs): Deterministic Python discovery (`>= 3.12, < 3.15`) and offline dependency version inspection.
- [manifest.rs](file:///C:/AI/SON/crates/son-python-runtime/src/manifest.rs): Strict `worker_manifest.json` v1.0 parser and fail-closed security validator.
- [protocol.rs](file:///C:/AI/SON/crates/son-python-runtime/src/protocol.rs): Length-prefixed JSON v1.0 framing + correlation checks.
- [worker.rs](file:///C:/AI/SON/crates/son-python-runtime/src/worker.rs): Child process spawner, `WinJobObject` containment, stderr scrubbed ring buffer, handshake, deadline/cancellation, and teardown.
- [manager.rs](file:///C:/AI/SON/crates/son-python-runtime/src/manager.rs): `PythonRuntimeManager` coordinating concurrency, exclusive worker locks, `CircuitBreakerRegistry`, bounded restarts, idle reaping, and `HealthMonitor`.
- [error.rs](file:///C:/AI/SON/crates/son-python-runtime/src/error.rs): Error taxonomy mapping directly to `OperationErrorClass`.

## 2. Runtime Discovery Order (`discover_python_runtime`)
1. **SON-managed runtime (`SonManaged`):** Probes `<python_dir>/.venv/Scripts/python.exe`, `<root_dir>/python-runtime/python.exe`, `<data_dir>/python-runtime/python.exe`, executable-adjacent `python-runtime/`, and repository `C:\AI\SON\python\.venv\Scripts\python.exe`.
2. **Explicitly configured (`ExplicitlyConfigured`):** `SonConfig.python.configured_executable` or `SON_PYTHON_EXE`.
3. **Optional fallback (`SystemFallback`):** Disabled by default (`allow_system_python_fallback = false`). Never silently pulls arbitrary `PATH` Python interpreters or installs packages on startup.

## 3. Lifecycle States (`WorkerLifecycleState`)
`Discovered` → `Available` → `Starting` → `Ready` ⇄ `Busy` → `Stopping` → `Stopped` (or `Failed` / `Disabled`).

## 4. Resource & Concurrency Controls
- Workers start lazily on first invocation or explicit `python.worker.start` — zero workers spawn during backend bootstrap.
- Bounded global worker semaphore (`SonConfig.python.max_concurrent_workers`, default `2`, range `1..=8`).
- Per-worker serialized `exec_lock` preventing duplicate processes for single-concurrency workers.
- Idle worker cleanup runs on the `idle-maintenance` background loop (`reap_idle_workers`) once `idle_shutdown_secs` elapses (default `120s`).
- Bounded crash recovery retries idempotent operations at most once per call within `max_restarts` (`3`), tripping `CircuitBreakerRegistry` (`python_worker:<id>`) strictly on infrastructure/crash/timeout faults.
