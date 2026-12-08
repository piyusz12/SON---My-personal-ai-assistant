# SON V6.0 System Architecture (`SYSTEM_ARCHITECTURE.md`)

**Date:** 2026-12-08  
**Branch:** `rustification`  

---

## Polyglot Authority Boundaries
- **Rust (`crates/*`, `apps/son-backend`):** Single authoritative platform runtime owning `AgentEngine`, `WorkflowEngine`, `AutomationEngine`, persistent SQLite state + leases, `DefensiveToolRegistry`, `SecurityPolicyEngine`, `ApprovalManager`, `BrowserManager` + Credential Broker, `WindowsComputerUse`, `ConnectorManager`, `MemoryManager` + Goals/Projects, `ProfileManager`, `ProviderRouter`, `RuntimeSupervisor`, `PythonRuntimeManager`, and Authenticated Named Pipe / HTTP / WS IPC.
- **C# / `.NET 8` WPF (`SON.Desktop`):** Pure presentation MVVM desktop shell, onboarding, conversation workspace, coworker hubs (`My Work`, `Goals`, `Projects`, `Research`, `Files & Artifacts`, `Approvals`), Obsidian/Porcelain themes, and tray lifecycle management.
- **Python (`python/workers/*`):** Strict Job-Object-contained, env-scrubbed, manifest-validated stdio workers for document extraction and ML processing.

---

## Architecture Diagram

```mermaid
flowchart TB
    UI["WPF .NET 8 Desktop (SON.Desktop)"]
    IPC["Authenticated Named Pipe / HTTP IPC (son-ipc)"]
    Core["AgentEngine (son-core): Resolver -> Context -> Planner -> Policy -> Orchestrator -> Verifier -> Composer"]
    Gov["SecurityPolicyEngine + ApprovalManager + CredentialBroker (son-security / son-windows)"]
    State["Profile-Scoped SQLite State: Memory, Side-Chats, Goals/Projects, Workflows, Automations, Leases"]
    Exec["Execution Targets: ProviderRouter, Browser CDP, Windows UIA, Connectors SDK, Dynamic Skills, Python Workers"]

    UI <--> IPC
    IPC <--> Core
    Core <--> Gov
    Core <--> State
    Core --> Exec
```
