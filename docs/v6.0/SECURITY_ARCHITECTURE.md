# SON V6.0 Security Architecture

## Defense-in-Depth Security Boundaries

1. **Identity, Session & Policy Gate (`son-security`, `son-execution`)**
   - `SecurityPolicyEngine` enforces user authorization, tool risk tiers (`Low`, `Medium`, `High`), and HMAC-SHA256 replay-protected approvals (`ApprovalManager`).
   - `ActionExecutor::execute` forwards verified `decision.approval_id` (`_approval_id`) into `conn.*` tools AFTER canonical argument hashing, fixing prior approval-ID propagation gaps between tool dispatch and `ConnectorExecutionLedger`.

2. **Three-Tier Connector Scoped Trust (`son-connectors`)**
   - `ReadOnly`, `AskEveryTime`, and `AllowSpecificActions` are persisted per profile and enforced at invocation time before calling external endpoints.
   - OAuth 2.0 PKCE + Personal Tokens are stored exclusively inside per-profile Windows DPAPI vaults (`credentials.dpapi`) and scrubbed from logs.

3. **Agent-Mode Policy Mediation (`son-core::agent_engine`)**
   - `PolicyMediator` verifies every LLM-proposed tool against active `AgentMode` (`Ask` blocks all tools; `Research` blocks mutating write/send tools) before `ExecutionRouter` runs.

4. **Browser Credential & Child Process Containment (`son-browser`, `son-windows`, `son-mcp`)**
   - `BrowserCredentialBroker` isolates website passwords in DPAPI and releases them only across the in-memory CDP DOM fill boundary after strict HTTPS origin verification and operator confirmation.
   - Chromium (`2048 MiB`), `ControlledShellRunner` (`1024 MiB`, max 4 procs), Python workers (`WinJobObject`), and stdio `MCPManager` servers (`512 MiB`, max 4 procs) are wrapped with Win32 `WinJobObject` (`KILL_ON_JOB_CLOSE`).
