# SON V7.0 — Live Agent Runtime & Voice Interaction

**Date:** 2026-12-23  
**Modules:** `crates/son-core/src/live_computer.rs`, `crates/son-voice/src/live_voice.rs`, `crates/son-ipc/src/live_handlers.rs`

## 1. Session State Machine

`LiveSessionState` (persisted metadata-only in `memory/live_sessions.db`):

- `idle` — Default initial posture. Screen capture is **OFF**.
- `observing` — Active live session (capture only runs if `capture_enabled` is explicitly `true`).
- `planning` — Building context from the latest fenced `DesktopObservation` for a submitted goal.
- `executing` — Delegating execution through `HostAgent` → `SonOrchestrator` → `PolicyEngine` / `ApprovalManager`.
- `awaiting_approval` — Paused waiting on explicit human approval for a protected action.
- `paused` — User or voice (`pause` / `wait` / `ruko`) paused observation; ephemeral frame slot cleared immediately.
- `manual_control` — User invoked `Take Control` (`take_control` / `chhod do`); active tasks cancelled and automation paused.
- `stopped` — Session ended cleanly or emergency Kill Switch engaged (`kill_switch_engaged: true`).
- `recovery_required` — Assigned automatically on backend startup whenever any prior session remained in `observing`, `planning`, `executing`, `awaiting_approval`, `paused`, or `manual_control`. **Never auto-resumes consequential actions**; user must call `live.recover` (Acknowledge button).

## 2. Live Voice Interruption & Staging (`son-voice/src/live_voice.rs`)

- **Interruption Classifier (`detect_voice_interruption`):** Evaluated **before** any LLM invocation across English, Hinglish, and Hindi Devanagari:
  - `TakeControl`: `take control`, `let me do this`, `hands off`, `chhod do`, `main kar lunga`, `छोड़ दो`, `मैं कर लूंगा`
  - `Cancel`: `cancel`, `abort`, `never mind`, `radd karo`, `rehne do`, `रद्द करो`, `रहने दो`
  - `Stop`: `stop`, `stop now`, `halt`, `kill switch`, `band karo`, `bas karo`, `बंद करो`, `बस करो`
  - `Pause`: `pause`, `hold on`, `freeze`, `thoda ruko`, `थोड़ा रुको`
  - `Wait`: `wait`, `one second`, `ruk`, `ruko`, `ruk jao`, `रुक`, `रुको`, `रुक जाओ`
  - `Resume`: `resume`, `continue`, `carry on`, `chalao`, `aage badho`, `जारी रखो`, `आगे बढ़ो`
  - Uses normalized word-boundary checks and a max 8-word utterance guard so `"open the stopwatch app"` or long conversational prose never causes false interruptions.
- **Echo Suppression (`EchoSuppressionGuard`):** Raises the effective VAD RMS threshold by `2.6x` during active TTS playback and for a `350 ms` decay cooldown afterward to prevent speaker bleed from self-triggering barge-in.
- **Partial vs Final Staging (`LiveUtteranceTracker`):**
  - Partial transcripts produce read-only `PartialPreparation` (`candidate_intent`, `candidate_tools`, `active_window_title`, `consequential_executed: false`).
  - Final transcripts deduplicate identical repeats within `1,500 ms` and mark `is_consequential_ready = true` only for non-duplicate, non-interruption finalized utterances.

## 3. Observe → Plan → Policy → Execute → Observe Again → Verify Loop

Implemented in `crates/son-ipc/src/live_handlers.rs::execute_live_task`:

1. Reject immediately if `kill_switch_engaged`.
2. Check active window against `LiveSafetySupervisor::check_window_allowed` (protected denylist + user deny/allow lists).
3. Observe before acting (`capture_pixels = capture_settings.capture_enabled`, never secretly capturing).
4. Wrap UIA, OCR, browser DOM, and vision text inside untrusted-data tags.
5. Route through existing `HostAgent::handle_request` (reuses `SonOrchestrator`, `PolicyEngine`, `ApprovalManager`, `ProviderRouter`, and all registered tools).
6. Observe again after execution to detect `screen_changed` and record `verified`, `action_ms`, `verify_ms`, and `LiveActionItem` in the bounded action ring buffer (max `100` items).

## 4. `live.*` IPC Surface

| Action | Purpose |
|---|---|
| `live.status`, `live.list_monitors`, `live.events`, `live.sessions` | Read-only state, displays, ring buffer (`<=200`), persisted metadata history |
| `live.start`, `live.pause`, `live.resume`, `live.stop`, `live.take_control` | Explicit lifecycle transitions |
| `live.kill_switch` | Atomic halt across live loops, active turns, voice/TTS, workflows, CDP browser, and Python workers |
| `live.recover` | Acknowledge `recovery_required` rows without replaying actions |
| `live.update_settings`, `live.preview` | Dynamic capture/privacy/overlay tuning & ephemeral base64 JPEG preview |
| `live.observe_once`, `live.submit_task` | Single observation or full Observe→Verify task cycle |
| `live.partial_transcript`, `live.voice_command` | Read-only partial staging & pre-LLM voice interruption routing |
