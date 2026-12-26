# SON V8.2 — Computer Use & Action Integration Report

**Milestone:** Project Skydive (Real-Time Multimodal Intelligence Prototype)  
**Date:** 2026-12-26

## 1. Architecture Preservation
- Reuses existing `HostAgent` -> `SonOrchestrator` -> `ExecutionRouter` -> `SecurityPolicyEngine` / `ApprovalManager` pipeline (`live.submit_task`).
- Reuses existing V7 `LiveSafetySupervisor`, `WindowManager`, Windows UI Automation, Chrome DevTools Protocol, and V8.1 `idempotency_ledger` / `repair_v81.rs`.
- Zero second/competing automation engine created.

## 2. Production Bug Fixed During V8.2 E2E
- **`live.submit_task` default `user_id` mismatch (`crates/son-ipc/src/live_handlers.rs`):** Previously defaulted to `"desktop_user"`, which `IdentityManager` rejected with `"Session error: Cannot create session for invalid user 'desktop_user'."` Updated to `"usr_primary"` (matching `dispatcher.rs`). Verified live in Scenario F (`ipc_status: "success"`, `task_status: "success"`).
- **Partial JSON settings compatibility (`crates/son-core/src/live_computer.rs`):** Added `#[serde(default)]` to `LiveCaptureSettings` and `LiveAudioSettings` so partial IPC payloads on `live.start` / `live.update_settings` succeed without dropping optional fields. Verified live in Scenario G (`partial_start_ok: true`) and in `v82_multimodal_skydive`.

## 3. Live Scenario F Result & Honest Finding
- **Command:** `live.submit_task({"goal": "List open windows right now"})`
- **IPC / Task Status:** `success` (authentication bug fixed!)
- **Observed Response:** `"Hello. How can I help you today?"` (`tools: []`, `verified: false`, `screen_changed: false`)
- **Root Cause Diagnosis:** Because `execute_live_task` prepends the fenced desktop context block (`<untrusted_external_content>`) before delegating to `HostAgent`, the small `qwen3.5:4b` model treated the prompt as conversational context instead of triggering the deterministic `list_open_windows` intent fast-path or issuing a tool call.
- **Recommended Follow-up (V8.2.1):** Route the bare `goal` string through `IntentRouter` before attaching fenced observation blocks (or place `goal` cleanly in the user message with desktop context in a secondary passive context block) so read-only desktop queries like `"List open windows right now"` deterministically invoke `list_open_windows`.

## 4. Safety Controls Retained
- Protected-window denylist (`keepassxc.exe`, etc.), coordinate freshness guard (`2,500 ms` default), app allowlist/denylist, and `RiskTier::High` approval gating remain enforced and passed `son-core --lib` (`19/19`).
