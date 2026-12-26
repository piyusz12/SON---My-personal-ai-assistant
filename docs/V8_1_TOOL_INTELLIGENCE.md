# SON V8.1 — Tool Intelligence & Dynamic Discovery

## 1. Objective
Prevent alphabetical tool starvation and eliminate hallucinated or unauthorized tool exposure during local LLM workflow planning without creating a duplicate tool registry.

## 2. Authoritative Implementation
- **Registry source of truth:** `DefensiveToolRegistry` in [crates/son-tools/](file:///C:/AI/SON/crates/son-tools/) (`130` registered tools exposed via `project.capabilities`).
- **Unified relevance ranking helper:** [`discover_relevant_tools`](file:///C:/AI/SON/crates/son-workflow/src/planner.rs#L259-L313) in `crates/son-workflow/src/planner.rs`, re-exported from [`crates/son-workflow/src/lib.rs`](file:///C:/AI/SON/crates/son-workflow/src/lib.rs).
  - Filters out disabled tools (`!d.enabled`), permanently denied operations (`son_security::policy::is_denied_operation(&d.name)`), and—whenever `policy` is provided—unauthorized tools (`policy.is_tool_authorized(&d.name)`) **before** ranking and truncation.
  - Prioritizes core filesystem, Git, system, web, shell, window, and document tools (`+50` core boost), objective-token matches in `name`/`description` (`+10` per token `>= 3` chars), and file/dir/git utilities (`+5`).
  - Caps serialized prompt schemas to the top `45` tools (exact `name`, `description`, `risk`, `params` with types, and `required` array) to fit safely within the `4096`-token local context budget.
- **Prompt grounding rules:** `build_planner_prompt` strictly instructs the planner to:
  - Emit only exact tool names present in `AVAILABLE_TOOLS` (forbidding invented names such as `computer.list_files`).
  - Include every parameter listed in a tool's `required` array with exact types.
  - Avoid calling `create_file` or `write_file` unless a concrete path is grounded in `OBJECTIVE` or `RELEVANT_CONTEXT`.
  - Keep independent read-only steps with `dependencies: []` for parallel scheduling.
  - Mark destructive/external actions `risk_tier='high'` and `requires_approval=true`.

## 3. Authoritative Validation Gate
All proposed tool calls pass through [`PlanValidator::validate_step`](file:///C:/AI/SON/crates/son-workflow/src/validator.rs#L130-L246):
1. Denied-operation check (`is_denied_operation`) -> `WorkflowError::SecurityRejected`.
2. Policy authorization check (`policy.is_tool_authorized`) -> `WorkflowError::SecurityRejected`.
3. Exact registry existence (`registry.get_definition`) -> `WorkflowError::ValidationFailed`.
4. Enabled/online check (`def.enabled`) -> `WorkflowError::ValidationFailed`.
5. Schema, required-field, type, and enum validation (`def.validate_arguments`) -> `WorkflowError::ValidationFailed`.
6. Traversal (`..`) and sensitive-path check (`\windows\system32`, `\windows\syswow64`, `\.ssh\`, `\.aws\`, `.env`, `.pfx`, `.pem`) -> `WorkflowError::SecurityRejected`.
7. Authoritative risk override (`classify_risk`) and forced `requires_approval` on `RiskTier::High`.
8. Forced `idempotent = false`, `retry_eligible = false`, `max_retries = 0` for `is_known_non_idempotent_tool` and `mcp.*`.

## 4. Known Limitation
- `WorkflowEngine::plan_workflow` passes `&self.registry` into `WorkflowPlanner::generate_plan`, whose existing public signature does not yet take `&self.policy`. In production prompting, `build_planner_prompt` filters `d.enabled && !is_denied_operation(&d.name)`; unauthorized tools remain blocked fail-closed by `PlanValidator::validate_step` before any execution occurs. Callers using `discover_relevant_tools(..., Some(&policy), limit)` receive full policy pre-filtering prior to ranking.

## 5. Verification Evidence
- `crates/son-core/tests/v81_repair_idempotency.rs` (`4/4` passed):
  - `scenario_a_and_b_tool_discovery_and_verified_file_creation`: confirmed `git_status` and `list_directory` are ranked while unauthorized `secret_admin_tool` is excluded.
  - `scenario_e_and_h_non_repairable_security_denials_and_nonexistent_tools`: confirmed hallucinated tool `computer.list_files` is rejected before execution.
- `crates/son-workflow/src/validator.rs` unit tests (`5/5` passed in `son-workflow --lib`).
- Live 30-task stochastic `Qwen3:8b` tool selection accuracy and hallucination rates are reported separately in [V8_1_LLM_EVALUATION.md](file:///C:/AI/SON/docs/V8_1_LLM_EVALUATION.md).
