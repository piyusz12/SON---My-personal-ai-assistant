# SON V8.1 — Baseline Audit

**Date:** 2026-12-26  
**Repository:** `C:\AI\SON` (`rustification` @ `5a32aad`, `128` Git status entries preserved untouched)  
**Baseline:** SON V8.0.1 (`Qwen3:8b` installed and resident on `http://localhost:11434`, `100% GPU`, `4096` ctx; `dist\`, `RC1`, `RC2` untouched).

## 1. Installed Local Model Inventory (Verified via `ollama list`)

- `Qwen3:8b` (`5.2 GB`, preferred planner — resident `5.6 GB` `100% GPU` at `4096` ctx)
- `mimo-v2.6:latest` (`6.6 GB`, coding)
- `qwen3.5:4b` (`3.3 GB`, general conversation)
- `qwen3-vl:8b` (`6.1 GB`, vision)
- `nomic-embed-text:latest` (`274 MB`, embeddings)

## 2. Exact V8.0.1 Gaps Targeted by V8.1

| Area | Existing Behavior | Specific V8.1 Gap |
|---|---|---|
| **Tool Discovery (`planner.rs`)** | Relevance-ranked top-45 enabled tools | Does not exclude denied operations (`is_denied_operation`) or explicitly unauthorized tools before prompting the LLM |
| **Argument Validation (`validator.rs`)** | Separates `ValidationFailed` vs `SecurityRejected` and checks registry schema | Does not validate path/scope safety (traversal `..`, system dirs, credential paths) as `SecurityRejected` inside `validate_step` |
| **Single-Pass Self-Correction (`project.plan`)** | Single attempt only; `09`/`10` failed when `Qwen3:8b` omitted required `'path'` on `create_file` | Missing strict max-1 automatic repair pass gated to recoverable schema errors only (never security denials/approvals/destructive/external ops) |
| **Idempotency & Lost-Ack Recovery (`goals.rs`)** | `project_tasks` tracks `attempt_count` and `recovery_state` | Missing durable `idempotency_ledger` table preventing duplicate side effects across timeouts, retries, and restarts |
| **WPF Task Controls & Feedback (`GoalsProjectsView`)** | `Execute`, `Verify`, `Cancel`, status badge, `RecoveryState` | Missing `Approve`, `Reject`, `Retry` buttons wired to backend IPC plus concise repair/validation/approval status lines |
| **Thermal Telemetry** | Peak `86.75°C` observed in V8.0.1 back-to-back `Qwen3:8b` run | Needs sustained clock/power/temp/`clocks_event_reasons.active` telemetry audit without altering firmware/thermal protections |

## 3. Non-Negotiable Preservation

- Zero rewrite of `son-workflow::WorkflowEngine`, WPF, or Rust crates.
- Zero model downloads/deletions; zero silent cloud fallback.
- Zero edits to `dist\`, `rc-staging\SON-V7.2-RC1\`, `rc-staging\SON-V7.2-RC2\`, or real `memory\`/`data\`.
