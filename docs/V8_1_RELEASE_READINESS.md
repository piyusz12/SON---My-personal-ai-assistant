# SON V8.1 — Release Readiness & Repository Status

## 1. Milestone Verdict
**Ready for controlled local V8.1 engineering acceptance — NOT packaged as RC3 and NOT production-certified or code-signed.**

Every core V8.1 requirement implemented and verified:
- Authoritative relevance-ranked tool discovery (`discover_relevant_tools`) with unauthorized/denied pre-filtering when `policy` is supplied.
- Strict separation between recoverable schema errors (`WorkflowError::ValidationFailed`) and non-repairable security/traversal/policy denials (`WorkflowError::SecurityRejected`).
- Single-pass self-correction (`repair_v81.rs`, `is_repairable_validation_error`, `project.plan`, `project.repair_call`): max 1 attempt, grounded paths only, same tool only, no risk escalation, zero execution during repair.
- Durable SQLite `idempotency_ledger` + deterministic SHA-256 key (`project_id|task_id|tool|canonical_args`), verified across immediate replays, simulated lost acknowledgements (`RECONCILED_EXISTING_STATE`), and real backend restarts.
- Wired operator IPC + WPF controls (`project.approve_task`, `project.reject_task`, `project.retry_task`, `GoalsProjectsView.xaml`, `GoalsProjectsViewModel.cs`) with arg-hash-bound approvals and live populated Dark/Light visual inspection.
- Reuses existing V7 `WorkflowEngine` and preserves all existing user modifications, V7.2.1 RCs, `dist\`, and Ollama models.

## 2. Repository & Artifact Preservation
- **Branch / HEAD:** `rustification` @ `5a32aad`
- **`git status --short` entries:** `138` (baseline `128` prior to V8.1 edits; zero `git reset`, `git clean`, `git stash`, `git commit`, or `git push` executed).
- **Untouched artifacts:** `dist\`, `rc-staging\SON-V7.2-RC1\`, `rc-staging\SON-V7.2-RC2\`, real `%LOCALAPPDATA%\SON` databases/configs, and Ollama model store (`mimo-v2.6:latest`, `qwen3.5:4b`, `qwen3-vl:8b`, `nomic-embed-text:latest`, `Qwen3:8b`).
- **Stray processes:** `0` (`Get-Process son-backend,SON.Desktop`).
- **Signing status:** Local unsigned Release binaries (`NotSigned`). No RC3 package generated.

## 3. Deliverables Index (10 / 10 Complete)
1. [V8_1_BASELINE_AUDIT.md](file:///C:/AI/SON/docs/V8_1_BASELINE_AUDIT.md)
2. [V8_1_TOOL_INTELLIGENCE.md](file:///C:/AI/SON/docs/V8_1_TOOL_INTELLIGENCE.md)
3. [V8_1_ARGUMENT_REPAIR.md](file:///C:/AI/SON/docs/V8_1_ARGUMENT_REPAIR.md)
4. [V8_1_IDEMPOTENCY.md](file:///C:/AI/SON/docs/V8_1_IDEMPOTENCY.md)
5. [V8_1_EXECUTION_RECOVERY.md](file:///C:/AI/SON/docs/V8_1_EXECUTION_RECOVERY.md)
6. [V8_1_LLM_EVALUATION.md](file:///C:/AI/SON/docs/V8_1_LLM_EVALUATION.md)
7. [V8_1_SECURITY_REPORT.md](file:///C:/AI/SON/docs/V8_1_SECURITY_REPORT.md)
8. [V8_1_PERFORMANCE_REPORT.md](file:///C:/AI/SON/docs/V8_1_PERFORMANCE_REPORT.md)
9. [V8_1_TEST_REPORT.md](file:///C:/AI/SON/docs/V8_1_TEST_REPORT.md)
10. [V8_1_RELEASE_READINESS.md](file:///C:/AI/SON/docs/V8_1_RELEASE_READINESS.md)

## 4. Recommended V8.2 Follow-Ups (Discovered Empirically)
1. **Eliminate planner/embedder VRAM thrashing** in [`memory_bridge.rs`](file:///C:/AI/SON/crates/son-workflow/src/memory_bridge.rs): avoid `ollama.embed` (`nomic-embed-text:latest`) swapping `Qwen3:8b` out of VRAM during `retrieve_planning_context` and `record_failed_workflow` under `OLLAMA_MAX_LOADED_MODELS=1` (saves ~`5 s` per plan and avoids repeated reloads).
2. **Pass `&SecurityPolicyEngine` into `WorkflowPlanner::generate_plan`:** prevents `git_diff` (or other policy-disallowed tools) from appearing in `AVAILABLE_TOOLS` prompts before `PlanValidator` rejects them.
3. **Bind `project.workspace_path` as `allowed_roots` in `project.execute_task`:** strengthens scope containment beyond traversal/OS/credential checks whenever a project configures an explicit workspace folder.
4. **Update WPF header subtitle** (`V8.0` -> `V8.1`) and add minor vertical tightening so `Approve`/`Reject` buttons on the 3rd task card sit above the fold at default window height.
5. **Tighten parameter examples in `build_planner_prompt`** for `search_files` (`directory`) and `read_file` (`path`) to reduce omissions like `doc_02`.
6. **Code signing & RC3 packaging:** only after explicit release authorization.
