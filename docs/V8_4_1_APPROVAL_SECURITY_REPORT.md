# SON V8.4.1 — ApprovalManager Binding & Security Architecture Report

**Date:** 2026-12-27

## 1. End-to-End Request Path Closed

`Named Pipe IPC (named_pipe.rs)` → `ProtocolDispatcher` → `computer_use_handlers.rs` → `multi_app_handlers.rs` → `ComputerActionTarget` (`multi_app_v84.rs`) → `ApprovalManager::verify_and_consume` (`approval.rs`) → `WindowsComputerUse::click_element_pinned` / `enter_text_pinned` (`computer_use.rs`).

## 2. Cryptographic Action Binding (`ComputerActionTarget`)

Every consequential raw action (`computer.click_element`, `computer.enter_text`, and `cross_app_transfer`) binds ALL of the following fields inside `ApprovalManager`'s canonical SHA-256 argument hash and constant-time HMAC-SHA256 signature (`approval_id | tool_name | args_hash | user_id | session_id`):

- Authenticated `user_id` and `session_id`
- `task_id` and `workflow_id`
- Exact `operation` (`computer.click_element` or `computer.enter_text`)
- `app_kind`, lowercase `process_name`, `resolved_pid`, and pinned `hwnd`
- Strict UIA target identity: `automation_id`, `element_name`, `control_type_id`, `element_class_name`, plus requested selectors (`selector_automation_id`, `selector_name`)
- `text_sha256` and `text_len` (**never** plaintext text/passwords in `ApprovalManager` arguments, audit logs, or SQLite!)
- `params_sha256` (canonical hash of `action_params`)
- Unique UUIDv4 `approval_id`, `expires_at` TTL, and single-use `ApprovalStatus` state machine (`Pending` → `Approved` → `Consumed`, or `Denied` / `Expired` / `Cancelled`)

## 3. Eleven-Step Pre-Execution Validation Order

1. Authenticate IPC connection (`named_pipe.rs` rejects non-`handshake`/`ping` calls with `UNAUTHORIZED` when `SON_IPC_TOKEN` is set) and authorize `actor`.
2. Reject immediately if Kill Switch is engaged.
3. Require non-empty `session_id` and `approval_id`.
4. Resolve pinned live window (`hwnd` exact lookup — zero fallback to unrelated open windows).
5. Enforce `LiveSafetySupervisor::check_window_allowed`.
6. Confirm live `hwnd`, `resolved_pid`, `process_name`, and `app_kind` match approved target.
7. Scan for unexpected dialogs (`detect_unexpected_dialog`) — halts with `NEEDS_USER_INTERVENTION` **before consuming the ticket**.
8. Re-resolve UIA control strictly via `resolve_exact_uia_element` — rejects missing, disabled, ambiguous, or drifted controls (zero substring/fuzzy fallback).
9. Verify canonical digest + constant-time HMAC + expiry + state and **atomically consume** via `DashMap::get_mut` shard write lock inside `ApprovalManager::verify_and_consume`.
10. Execute exclusively via `click_element_pinned` or `enter_text_pinned`, re-checking `hwnd`, `resolved_pid`, `process_name`, and exact UIA identity immediately prior to interaction.
11. Independently verify post-action state (`enter_text` uses whitespace-normalized strict UIA readback).

## 4. Text-Entry, Click, Kill Switch & Restart Protections

- **Text entry:** `computer.request_action_approval` returns a redacted, truncated preview (`<= 120` chars) and `text_sha256`; raw text never enters `ApprovalManager` arguments or SQLite (`approval_preview` and `payload_text` are cleared before SQLite serialization).
- **Click:** Exact control match required; zero fallback to similarly named controls or alternate HWNDs.
- **Kill Switch:** `cancel_active_multi_app_on_kill` marks active checkpoints `cancelled`, calls `cancel_request` on both `Pending` and `Approved` unconsumed tickets, drains tracked raw action ticket IDs, and invokes `ApprovalManager::revoke_by_prefix("computer.", "kill_switch")`.
- **Restart:** `ApprovalManager::new` generates a fresh ephemeral 256-bit CSPRNG signing key per process, invalidating all prior tickets fail-closed; `MultiAppCheckpointStore` marks incomplete tasks `recovery_required` and holds zero raw payload on disk.
- **Read-only preservation:** `computer.list_windows`, `computer.inspect_window`, `computer.read_text`, `computer.detect_dialogs`, and `computer.multi_app_status` remain inspection-only without blanket approval prompts.

## 5. Exact Source Files Modified in V8.4.1

- [approval.rs](file:///C:/AI/SON/crates/son-security/src/approval.rs) (`revoke_by_prefix` + corrupted-HMAC & prefix-revoke test)
- [multi_app_v84.rs](file:///C:/AI/SON/crates/son-core/src/multi_app_v84.rs) (`ComputerActionTarget`, `sha256_hex_str`, `resolve_exact_uia_element`, in-memory preview/ticket tracking)
- [lib.rs](file:///C:/AI/SON/crates/son-core/src/lib.rs) (re-exports)
- [computer_use.rs](file:///C:/AI/SON/crates/son-windows/src/computer_use.rs) (`click_element_pinned`, `enter_text_pinned`)
- [computer_use_handlers.rs](file:///C:/AI/SON/crates/son-ipc/src/computer_use_handlers.rs) (routes `computer.request_action_approval`)
- [multi_app_handlers.rs](file:///C:/AI/SON/crates/son-ipc/src/multi_app_handlers.rs) (11-step binding, atomic `verify_and_consume`, Kill Switch prefix revoke)
- [LiveComputerModels.cs](file:///C:/AI/SON/SON.Desktop/Models/LiveComputerModels.cs), [LiveComputerViewModel.cs](file:///C:/AI/SON/SON.Desktop/ViewModels/LiveComputerViewModel.cs), [LiveComputerView.xaml](file:///C:/AI/SON/SON.Desktop/Views/LiveComputerView.xaml) (approval SHA-256 digest + redacted preview)
- [v84_multi_app_computer_use.rs](file:///C:/AI/SON/crates/son-core/tests/v84_multi_app_computer_use.rs) (updated struct initializer)
- [v841_computer_security.rs](file:///C:/AI/SON/crates/son-ipc/tests/v841_computer_security.rs) (new 17-invariant integration test suite)
