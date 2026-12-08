# Milestone 5 — Browser & Persistent Computer Environment (`M5_COMPUTER_ENVIRONMENT`)

**Status:** Complete & Verified  
**Primary Crates:** `son-windows`, `son-browser`, `son-mcp`

## Delivered Capabilities

1. **Explicit Isolation Posture & Job Containment (`son-windows`)**
   - Added `IsolationLevel` (`LogicalWorkspaceJail`, `ProcessJobContainment`, `DedicatedPersistentBrowserProfile`, `EphemeralMicroVm`) and `IsolationPostureReport` ([isolation.rs](file:///C:/AI/SON/crates/son-windows/src/isolation.rs)).
   - Attached `WinJobObject` process-tree containment directly inside `ControlledShellRunner::run` ([shell.rs](file:///C:/AI/SON/crates/son-windows/src/shell.rs)).

2. **Persistent Browser Profiles, Credential Broker & Job Containment (`son-browser`)**
   - Implemented `PersistentProfileRegistry` and `BrowserCredentialBroker` backed by Windows DPAPI (`browser_secrets.dpapi`) with strict HTTPS origin validation and zero LLM/log secret leakage ([credentials.rs](file:///C:/AI/SON/crates/son-browser/src/credentials.rs)).
   - Wired `WinJobObject` process-tree containment, `isolation_posture()`, and `fill_with_credential_broker(...)` into `BrowserManager` ([manager.rs](file:///C:/AI/SON/crates/son-browser/src/manager.rs)).

3. **MCP Child Containment (`son-mcp`)**
   - Attached `WinJobObject` cleanup & memory/process limits to stdio MCP child processes and released handles on `disconnect_server` ([manager.rs](file:///C:/AI/SON/crates/son-mcp/src/manager.rs)).

## Verification

- Verified with `cargo test -p son-windows -p son-browser -p son-mcp -j 2 -- --test-threads=1` and strict `cargo clippy -- -D warnings`.
