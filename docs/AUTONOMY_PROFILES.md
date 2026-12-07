# SON V4.2 — Autonomy Profiles (`crates/son-automation/src/autonomy.rs`)

SON V4.2 enforces three explicit, user-selectable autonomy profiles validated deterministically before every workflow submission:

| Profile | Capabilities | Restrictions |
|---|---|---|
| `ObserveOnly` | Monitor approved triggers/conditions, collect permitted read-only telemetry/metadata, notify user | Rejects ALL mutating or non-Low-risk tools (`create_file`, writes, browser clicks/fills, desktop typing, shell commands) |
| `Assisted` *(Default)* | Prepare plans, perform permitted read/inspection operations, request explicit user approval before protected or mutating steps | Any mutating, Medium-risk, or High-risk operation forces explicit human approval (`requires_approval = true`) |
| `BoundedAutonomous` | Opt-in autonomous execution of allowlisted Low/Medium operations strictly inside canonical `allowed_roots` with run-rate, runtime, output, and auto-pause failure caps | Enforces explicit `allowed_tools` + `allowed_roots`; still ALWAYS forces fresh approval on High-risk operations (`browser.upload`, `browser.click` external form submit, etc.) |

## Permanently Prohibited Autonomous Actions

Regardless of autonomy profile, `validate_routine_definition_security` and `enforce_routine_plan_security` refuse:
- User data deletion (`delete_path`)
- External messaging (`confirm_whatsapp_draft`, `whatsapp_confirm`)
- Unrestricted shell or PowerShell execution (`run_powershell`, `powershell`, `cmd`, `bash`)
- Sandbox/arbitrary code runners (`e2b_execute`) and all `son_security::policy::is_denied_operation` entries.
