# SON V5.0 Agent Capabilities & Execution Modes

Defined in [`crates/son-profiles/src/profile.rs`](../crates/son-profiles/src/profile.rs) (`AgentMode`) and enforced in [`crates/son-core/src/v5_platform.rs`](../crates/son-core/src/v5_platform.rs) + `ChatView`.

## Modes
- **`ask` (`Ask`)**: Conversational Q&A mode (`filter_tools_for_agent_mode` passes no multi-step LLM tools). Explicit fast-path deterministic local commands remain available.
- **`research` (`Research`)**: Exposes web search, browser observation, file reading, list queries, and read-only connector tools (`conn.*` excluding `create_*`).
- **`task` (`Task`)**: Exposes full registered workspace, file, workflow, automation, and connector tools gated by `SecurityPolicyEngine`.
- **`computer_use` (`ComputerUse`)**: Focuses on Windows UI Automation, window capture, screen inspection, and isolated Chromium sessions.
- **`automation` (`Automation`)**: Focuses on workflows, scheduled routines, triggers, and external service actions.
- **`developer` (`Developer`)**: Maps LLM inference to `TaskRole::Coding` and exposes Git, Docker, VS Code, codebase, terminal, Python worker (`py.*`), and GitHub tools (`conn.github.*`).

**Invariant:** No `AgentMode` bypasses `SecurityPolicyEngine`, HMAC approvals, workspace filesystem jails, or connector `read_only` guards.
