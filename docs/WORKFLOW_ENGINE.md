# SON V4 — Workflow Engine & Execution Orchestrator (`son-workflow`)

**Crate:** `crates/son-workflow`  
**Owner Runtime:** `son-core::SonOrchestrator::workflow` (`Arc<WorkflowEngine>`)

## 1. Responsibilities

The `son-workflow` crate turns SON into a stateful, inspectable, durable personal AI agent capable of executing multi-step directed acyclic graphs (DAGs):

1. **Structured Planning (`WorkflowPlanner`):**
   - Queries `WorkflowMemoryBridge` for distilled past outcomes, patterns, preferences, and failure lessons.
   - Invokes local Ollama inference (`son-models::OllamaClient`) under VRAM-aware selection (`GpuManager`), bounded timeouts, and cancellation (`CancellationToken`).
   - Falls back cleanly to deterministic local templates (`try_deterministic_plan`) when Ollama is offline or unreachable — never silently calling external cloud LLMs.
   - Supports plan revisions (`is_revision = true`), mandating full revalidation before execution.

2. **Authoritative Plan Validation (`PlanValidator` & `dag`):**
   - Validates plan JSON version (`schema_version = "1.0"`), step limits (`<= 24`), and DAG integrity via Kahn's topological sort (`validate_and_toposort`), rejecting duplicate IDs, unknown dependencies, self-dependencies, and cycles.
   - Verifies every step's `tool_name` exists and is `enabled` in `son-tools::DefensiveToolRegistry` and passes `ToolDefinition::validate_arguments`.
   - Enforces `SecurityPolicyEngine::is_user_authorized`, `is_tool_authorized`, and denies `is_denied_operation`.
   - Elevates `risk_tier` and `requires_approval` authoritatively via `son-security::policy::classify_risk`, clamping timeouts and forbidding auto-retries on mutating/non-idempotent tools (`is_known_non_idempotent_tool`).

3. **Bounded DAG Orchestration (`WorkflowEngine`):**
   - Dispatches ready steps whose dependencies have all reached `StepStatus::Succeeded` up to a bounded `Semaphore` concurrency ceiling (`max_concurrent_steps = 2`, hard cap `4`, tailored to Ryzen 7 7840HS + 16 GB RAM).
   - Routes every tool execution exclusively through `son-execution::ExecutionRouter::route` -> `ActionExecutor` -> `SecurityPolicyEngine`.
   - Verifies every step's explicit `CompletionCondition` (`ToolSuccess`, `NonEmptyOutput`, `OutputContains`, `JsonFieldEquals`, `FileExists`) before marking `Succeeded`.
   - Classifies failures (`Transient`, `Permanent`, `Timeout`, `SecurityDenied`, `ApprovalRejected`, `ApprovalExpired`, `Validation`, `Interrupted`, `Cancelled`) and auto-retries ONLY `retry_eligible && idempotent && kind.is_auto_retryable()`.
   - Preserves completed steps honestly on partial failures without fabricating unverified rollbacks.
