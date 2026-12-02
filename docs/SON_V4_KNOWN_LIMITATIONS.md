# SON V4 — Known Limitations & Scope Boundaries

1. **Interactive GUI Verification (`SON.Desktop`):**
   - `WorkflowsView` and `WorkflowViewModel` are verified by compilation (`dotnet build SON.sln -c Release`) and automated headless xUnit tests (`MockIpcClient`) covering dashboard state, honest progress computation, approval dispatch, objective submission, and offline handling. Live interactive UI rendering across `WorkflowsView.xaml` was not launched in an interactive user desktop click-through harness in this session.
2. **Structured AI Plan Sensitivity on Small Local 3B–8B Models:**
   - Verified end-to-end JSON plan generation against local Ollama `llama3.2:latest` (`6.45 s` warm/cold observed) once hardened with explicit JSON shape examples and tolerant `CompletionCondition` deserialization. Smaller quantized models may still occasionally propose unknown tool names or omit required arguments, which `PlanValidator` intentionally rejects fail-closed rather than executing.
3. **Deterministic Offline Templates Scope:**
   - When Ollama is unavailable, `try_deterministic_plan` handles diagnostic/system/window/git multi-step goals deterministically. Arbitrary novel multi-step objectives return an honest `PlanningFailed` error rather than falling back silently to cloud LLMs.
4. **No Automatic Compensation / Undo Transactions:**
   - When a multi-step workflow fails midway or recovers from crash interruption, completed earlier steps remain intact and are reported accurately. External/filesystem side effects are never claimed to have been rolled back unless an explicit compensation step is authored and verified.
5. **Cross-Boot Approval Invalidation (Intentional Security Design):**
   - Because HMAC approval signing keys are ephemeral per backend process boot (`boot_id`), approvals granted prior to a backend crash or restart are marked `EXPIRED` during startup recovery and require fresh confirmation in the new process.
6. **Hardware Concurrency Cap:**
   - Default `max_concurrent_steps` is conservatively bounded to `2` (hard cap `4`) and single-model Ollama scheduling is preferred so total VRAM stays safely within the RTX 4060 8 GB / 16 GB system RAM envelope.
