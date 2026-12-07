# SON V4.2 — Event-Driven Trigger & Condition Monitoring Engine

## 1. Event Trigger Sources (`crates/son-automation/src/triggers.rs`)

- **Filesystem Triggers (`TriggerDefinition::Filesystem`)**:
  - Backed in runtime by `notify::RecommendedWatcher` (`ReadDirectoryChangesW` on Windows) and validated via [`FilesystemTriggerTracker`](file:///C:/AI/SON/crates/son-automation/src/triggers.rs).
  - Supports `Created`, `Modified`, `Renamed`, and `Removed` events strictly scoped to explicitly configured `root_dir` directories.
  - Enforces path traversal rejection (`..`), symbolic link / Windows reparse point (`FILE_ATTRIBUTE_REPARSE_POINT`) rejection, extension and filename filters, per-file size limits, metadata-only checks (no automatic file-content reads on event receipt), configurable debouncing (`debounce_ms`), duplicate OS notification suppression, and overflow (`need_rescan`) safe directory rescanning.
- **Process & Application Triggers (`TriggerDefinition::Process`)**:
  - Backed by [`ProcessTriggerMonitor`](file:///C:/AI/SON/crates/son-automation/src/triggers.rs) using `SysinfoProcessProbe` (`sysinfo`) in production and `MockProcessProbe` in deterministic tests.
  - Strictly rejects wildcard monitoring (`*`); monitors ONLY explicitly configured `process_names` for `Started`, `Stopped`, `Crashed`, or `Unavailable` transitions.
- **Internal SON Events (`TriggerDefinition::InternalEvent`)**:
  - Subscribes to `son_runtime::EventBus` typed events (`WorkflowCompleted`, `WorkflowFailed`, `BrowserSessionCrashed`, `ComputerUseFailed`, `ApprovalReceived`, `ApprovalExpired`, `BackendRecovered`).
  - Drops self-triggered recursion loops automatically unless explicitly enabled with bounded `max_recursion_depth` (`<= 3`).
- **Manual Run (`routine.run_now`)**: Dispatches an authorized workflow run on demand through the exact same `WorkflowEngine` pipeline.

## 2. Condition Monitoring (`crates/son-automation/src/conditions.rs`)

[`ConditionMonitor`](file:///C:/AI/SON/crates/son-automation/src/conditions.rs) evaluates typed declarative rules rather than arbitrary LLM scripts:

- Supported rules: `AppNotRunning`, `FolderHasMatchingFiles`, `WorkflowFailedRecently`, `BrowserSessionFailed`, `LocalServiceUnavailable`, `ResourceThresholdExceeded`.
- Enforces minimum evaluation intervals (`>= 5s`), debounce counts, cooldown windows, hysteresis thresholds (`threshold_percent - hysteresis_percent`), steady-state duplicate suppression (`!notify_while_same_state`), and `EventSourceHealth` reporting when monitored directories or sources become unavailable.
