# SON Component Dependency Map

## Polyglot Architecture Flow

```text
  SON.Desktop (.NET 8 WPF, C#)
      |-- Process & Job Object supervision (BackendProcessManager -> son-backend.exe)
      |-- Local user-data layout (SonPaths: %LOCALAPPDATA%\SON or SON_ROOT_DIR)
      v
  Authenticated Local IPC (Named Pipe \\.\pipe\son_desktop_ipc | WS 127.0.0.1:8765 | HTTP 127.0.0.1:8766)
      v
  apps/son-backend + crates/son-ipc (ProtocolDispatcher, 4-byte BE framed JSON)
      v
  crates/son-core (SonOrchestrator & HostAgent)
      |-- Identity & Profile Isolation ---> crates/son-profiles
      |-- Agent Planning & Verification --> agent_engine.rs + son-workflow (DAG, SQLite leases)
      |-- Background Routines ------------> crates/son-automation (SQLite WAL scheduler + FS/process triggers)
      |-- Persistent Personal/Goal Memory -> crates/son-memory (structured.rs, vector.rs, goals.rs)
      |-- AI Provider Routing & Budgets --> crates/son-providers + crates/son-models (Ollama, OpenAI, Anthropic, Gemini)
      |-- Action Mediation & Secrets -----> crates/son-security + crates/son-execution + crates/son-windows (DPAPI / UIA / Shell)
      |-- Web & Desktop Environments -----> crates/son-browser (CDP) + crates/son-tools + crates/son-mcp
      |-- External App Connectors --------> crates/son-connectors (GitHub, Google Calendar/Drive, Gmail, MS Graph, Slack, Notion)
      '-- Optional AI/Doc Extensions -----> crates/son-python-runtime ---> python/workers/* (stdio length-prefixed JSON)
```

## Rust Crate Workspace Graph (22 Members)

1. **Foundation Layer:** `son-config`, `son-telemetry`, `son-security`, `son-windows`, `son-runtime`
2. **State & Intelligence Layer:** `son-profiles`, `son-models`, `son-memory`, `son-providers`, `son-python-runtime`
3. **Capability & Execution Layer:** `son-tools`, `son-browser`, `son-mcp`, `son-connectors`, `son-vision`, `son-voice`, `son-execution`
4. **Orchestration & Boundary Layer:** `son-workflow`, `son-automation`, `son-core`, `son-ipc`, `apps/son-backend`

## Critical Ownership Boundaries Verified

- **Security Authority:** Rust (`SecurityPolicyEngine`, `PolicyMediator`, `ApprovalManager`) is the sole authorization authority; WPF only collects explicit confirmations and Python workers have zero approval or tool-registration authority.
- **Secret Boundary:** Secrets reside in DPAPI-encrypted vaults (`credentials_vault`) or environment `SecretRef`s; `providers.json`, `app_settings.json`, logs, and Python worker child environments remain stripped of credentials.
- **Data Isolation Boundary:** Profile memory, conversations, providers, connectors, workflows, automations, and budgets resolve dynamically under `profiles/<profile_id>/`.
