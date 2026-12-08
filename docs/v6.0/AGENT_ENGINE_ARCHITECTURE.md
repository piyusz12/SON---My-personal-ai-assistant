# SON V6.0 Agent Engine Architecture

## Overview

The V6.0 Agent Engine (`crates/son-core/src/agent_engine.rs`) replaces an unstructured inline ReAct loop with a modular, auditable, bounded execution pipeline integrated into `SonOrchestrator::process_request_with_stream`.

**Core design invariant:** The AI model proposes hypotheses, plans, and tool invocations; deterministic Rust code owns state transitions, security enforcement, resource limits, post-condition verification, and audit logging.

---

## Execution Pipeline Stages

1. **`AgentIntentResolver`**
   - Evaluates `IntentRouter::classify` combined with the active `AgentMode`, `TaskRole` selection (`DefaultChat`, `Coding`, `Planning`, `Vision`, `Summarization`), and `detect_clarification_need`.
   - When a high-impact or destructive/external request omits crucial targets (e.g., `"clean up my files"` without a directory path, or `"send an email to John about it"` without an address/content), returns a structured `ClarificationRequest` instead of guessing or silently acting. Self-contained path-anchored or informational queries proceed immediately without friction.

2. **`AgentContextBuilder`**
   - Assembles a bounded `AgentContextPacket` injecting:
     - Active `ProfileRecord` identity, personality, communication style, `work_context`, `project_context`, `favorite_apps`, and `favorite_services`
     - Active goals/milestones summary, personal facts, recent/side-conversation turns, vector semantic recall, and triggered skill instructions
     - Strict prompt layering via `PromptBuilder::build_system_prompt`, keeping user instructions and external data subordinate to `SecurityPolicyEngine`.

3. **`AgentPlanner`**
   - Builds an inspectable `AgentPlan` consisting of dependency-ordered `AgentStep` items classified by:
     - `StepType` (`InformationGathering`, `Clarification`, `ToolExecution`, `ConnectorAction`, `BrowserAction`, `ArtifactCreation`, `Verification`, `Synthesis`)
     - `IdempotencyClass` (`IdempotentRead`, `IdempotentWrite`, `NonIdempotentExternal`)
     - `StepRetryPolicy` (`max_retries`, `backoff_ms`)
     - `CompletionVerificationRule` (`None`, `NonEmptyOutput`, `FileExistsNonEmpty`, `ConnectorResponseId`, `BrowserStateMatch`)

4. **`PolicyMediator`**
   - Mediates every LLM-proposed tool call prior to calling `ExecutionRouter::route`.
   - Enforces tool registry presence, `enabled` status, and strict `AgentMode` capability boundaries (for example, rejecting write/mutation tools in `Ask` or `Research` modes even if hallucinated by a model).

5. **`ToolOrchestrator` + `AgentLoopGuard` (`AgentLoopLimits`)**
   - Enforces strict runtime bounds on every iteration and tool invocation:
     - `max_iterations` (clamped 1..=16)
     - `wall_clock_deadline_secs`
     - `token_budget` (optional cumulative input + output token cap)
     - `monetary_budget_usd` (optional cumulative cost cap)
     - `max_tool_calls`
     - `max_retries_per_step`
     - Cooperative `CancellationToken` checks
   - Produces deterministic `LoopTerminationReason` values surfaced in execution metadata and `SecurityAuditLogger`.

6. **`ToolObserver`**
   - Normalizes raw `ExecutionResult` outputs into `ObservedToolOutcome`, extracting created/written artifact paths and external connector identifiers (`id`, `message_id`, `event_id`, `issue_number`, `pr_number`, `page_id`, `url`).

7. **`OutcomeVerifier`**
   - Evaluates `CompletionVerificationRule` against actual runtime state before any step is considered verified:
     - `FileExistsNonEmpty`: checks disk metadata (`is_file() && len() > 0`) for created/exported files or screenshots.
     - `ConnectorResponseId`: verifies an external API confirmation ID or resource URL was returned rather than an unconfirmed `"ok"`.
     - `BrowserStateMatch`: verifies non-empty browser state and non-empty screenshot artifact if produced.

8. **`RecoveryManager`**
   - Inspects failures/timeouts with idempotency safety:
     - Transient failures on idempotent operations (`IdempotentRead` / `IdempotentWrite`) retry with bounded backoff up to `max_retries`.
     - `NonIdempotentExternal` calls are never blindly replayed on failure/timeout; instead, failures are transparently surfaced.

9. **`ResponseComposer`**
   - Composes operator-facing answers that append explicit `[Verification warning]` notes whenever any post-condition fails verification, and persists a structured `AgentExecutionSummary` into `InterfaceResponse::execution_metadata["agent_engine"]` and `SecurityAuditLogger`.
