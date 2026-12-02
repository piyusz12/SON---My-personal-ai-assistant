# SON V4.2 — Automation Security & Trigger Isolation Model

1. **Single Authoritative Security & Execution Spine**: Scheduled and event-triggered routines never execute tools directly; every run submits plans through `son-workflow::WorkflowEngine`, `PlanValidator`, `SecurityPolicyEngine`, `ApprovalManager`, and `SecurityAuditLogger`.
2. **Untrusted Trigger Payload Isolation**: Filesystem paths/filenames, process names, and internal event payloads are treated as untrusted data and wrapped via `wrap_trigger_payload_untrusted` (`son_security::wrap_untrusted_content` + `redact_secrets_str`). Event strings cannot modify `objective_template`, expand `allowed_tools` or `allowed_roots`, bypass approvals, or downgrade risk tiers.
3. **Version-Locked & Run-Bound Approvals**:
   - Approval prompts surface routine name, trigger source, run ID, workflow ID, tool, target, and sanitized arguments.
   - `AutomationEngine::approve_run` verifies that the approval belongs to the target `routine_id` and `run_id`, matches `WorkflowEngine`'s HMAC binding, AND verifies `run.routine_version == current_routine.version`. Editing a routine immediately invalidates stale approvals across updated versions.
4. **Canonical Folder & Symlink Defense**: Monitored folders and routine `allowed_roots` validate canonicalized paths, reject `..` traversal, reject symbolic links and Windows reparse points (`FILE_ATTRIBUTE_REPARSE_POINT`), enforce file-size caps, and never read file contents during filesystem watcher notifications.
5. **Global Safety Controls**: `automation.pause_all` blocks new automatic triggers (with audited emergency `automation.stop_active` cancelling running routine workflows), while auto-pause disables routines after `auto_pause_after_failures` consecutive failures.
6. **Zero Hidden Surveillance or Elevation**: No keylogging, webcam capture, background screen recording, or administrator elevation is used.
