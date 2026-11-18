# Model Context Protocol (MCP) Integration Specification & Architecture

**Project**: SON V3 — Personal AI Computer Assistant  
**Repository**: `C:\AI\SON`  
**Phase**: Phase 3 — MCP Integration, Dynamic Tool Schemas & Secure External Tool Ecosystem  
**Status**: Implemented & Verified  

---

## 1. Executive Summary

Phase 3 introduces an asynchronous, zero-trust **Model Context Protocol (MCP)** subsystem to SON V3. This subsystem enables SON to dynamically discover, connect to, and securely execute tools provided by external or local MCP servers over standard transports (`stdio`, `streamable_http`, and `sse`).

**Core Architectural Invariant**: MCP is strictly an integration layer. Discovered MCP tools never bypass SON's defense-in-depth security model. Every tool is converted into a validated Pydantic model, registered inside `DefensiveToolRegistry`, evaluated by `PolicyEngine`, gated by `ApprovalManager` for high-impact actions, and isolated so that untrusted outputs cannot hijack model execution.

---

## 2. High-Level Architecture Diagram

```mermaid
graph TD
    subgraph External_MCP_Ecosystem [External MCP Ecosystem]
        MCP_STDIO[Local MCP Subprocesses - stdio]
        MCP_HTTP[Remote MCP Servers - streamable_http / sse]
    end

    subgraph MCP_Subsystem [core/mcp Subsystem]
        CONFIG[MCPConfigManager - config/mcp_servers.json]
        MGR[MCPManager - Async Supervisor & Lifecycle Engine]
        CLIENT[MCPClient - Transport Wrapper]
        BRIDGE[SchemaBridge - JSON Schema -> Pydantic Models]
        ADAPTER[MCPToolAdapter - Risk Classification & Delimiter Wrapping]
        LIFECYCLE[ServerLifecycleTracker - Backoff & State Engine]
    end

    subgraph Core_Security_and_Execution [Core Security & Execution Spine]
        HOST[HostAgent - Central Orchestration Authority]
        ROUTER[ExecutionRouter - Tier 1 Native Dispatcher]
        REGISTRY[DefensiveToolRegistry - Pydantic Validation]
        POLICY[PolicyEngine - Risk Evaluation & Allowlist]
        APPROVAL[ApprovalManager - Cryptographic Approval Gate]
        SANITIZER[Sanitizer - untrusted_external_content Wrapper]
        AUDIT[AuditLogger - Immutable Audit Trail]
    end

    MCP_STDIO <-->|stdio pipes| CLIENT
    MCP_HTTP <-->|HTTP / SSE| CLIENT
    CONFIG -->|Load & Persist| MGR
    MGR -->|Supervise| CLIENT
    MGR -->|Track State| LIFECYCLE
    CLIENT -->|Raw Tool Schemas| BRIDGE
    BRIDGE -->|Validated Pydantic Model| ADAPTER
    ADAPTER -->|Register mcp.* Tools| REGISTRY
    
    HOST -->|Route Request| ROUTER
    ROUTER -->|Policy Evaluation| POLICY
    POLICY -->|High-Risk Gate| APPROVAL
    ROUTER -->|Dispatch| REGISTRY
    REGISTRY -->|Invoke Handler| ADAPTER
    ADAPTER -->|Call Tool| MGR
    ADAPTER -->|Enclose Output| SANITIZER
    ADAPTER -->|Log Events| AUDIT
```

---

## 3. Subsystem Components & Responsibilities

### 3.1 `MCPClient` (`core/mcp/client.py`)
- Wraps the official Model Context Protocol Python SDK (`mcp` v2.3.0).
- Provides unified asynchronous transport support:
  - **`stdio`**: Manages child process lifecycle, pipes, and clean termination.
  - **`streamable_http`**: High-performance HTTP chunked streaming client.
  - **`sse`**: Server-Sent Events client for legacy or remote event streams.
- Strict startup and request timeouts prevent hung connections from freezing the host.
- Normalizes server tool responses and protocol error structures.

### 3.2 `MCPManager` (`core/mcp/manager.py`)
- Global asynchronous lifecycle supervisor (`mcp_manager`).
- Concurrent non-blocking initialization of enabled servers.
- **Failure Isolation**: Crashing or unresponsive servers are isolated immediately; healthy servers continue operating without degradation.
- Tool invocation router with thread-safe concurrency locks per server.

### 3.3 `ServerLifecycleTracker` (`core/mcp/lifecycle.py`)
- Finite state machine tracking lifecycle phases:
  - `DISABLED` -> `DISCONNECTED` -> `CONNECTING` -> `CONNECTED` -> `DISCOVERING_TOOLS` -> `READY` -> `RECONNECTING` -> `ERROR` -> `STOPPING`.
- **Exponential Backoff with Jitter**:
  $$\text{Delay} = \min(60.0, \text{base}^{\text{attempts}} + \text{uniform}(0.1, 0.5))$$
- Strict bounding: After exceeding `max_reconnect_attempts`, transitions to `ERROR` and ceases automatic retry loops.

### 3.4 `SchemaBridge` (`core/mcp/schema_bridge.py`)
- Dynamically converts JSON Schema `inputSchema` definitions into validated Pydantic models via `pydantic.create_model`.
- **Safety Bounds**:
  - Enforces recursion and nesting depth limit: `MAX_SCHEMA_DEPTH = 5`.
  - Rejects malformed schemas or type injection attempts.
- **Namespacing**: Enforces deterministic naming convention:
  $$\text{tool\_name} = \text{mcp}.\{\text{clean\_server\_id}\}.\{\text{clean\_tool\_name}\}$$

### 3.5 `MCPToolAdapter` (`core/mcp/tool_adapter.py`)
- Bridges discovered MCP tools into SON's `DefensiveToolRegistry`.
- Deterministic heuristic risk classification:
  - High risk: `delete`, `drop`, `kill`, `shutdown`, `destroy`, `purge`, `format`.
  - Medium risk: `write`, `create`, `update`, `modify`, `post`, `upload`, `set`.
  - Low risk: `get`, `read`, `list`, `search`, `fetch`, `query`.
  - Supports server-level `risk_overrides`.
- **Untrusted Output Enclosure**: Automatically encloses all MCP tool output within `<untrusted_external_content>` tags, neutralizing prompt injection attacks before data reaches LLM reasoning.

### 3.6 `MCPConfigManager` (`core/mcp/config.py`)
- Persists server definitions in `config/mcp_servers.json`.
- **Child Environment Sanitization**: When launching stdio subprocesses, strips host environment variables to prevent accidental credential leakage. Only `SAFE_CHILD_ENV_VARS` (`PATH`, `SYSTEMROOT`, `TEMP`, `PYTHONPATH`, etc.) and explicit `environment_refs` are forwarded.

---

## 4. Configuration Schema (`config/mcp_servers.json`)

```json
{
  "version": "1.0",
  "servers": [
    {
      "id": "filesystem",
      "name": "Local Filesystem Server",
      "transport": "stdio",
      "command": "python",
      "args": ["-m", "mcp_server_filesystem", "C:\\AI\\SON\\workspace"],
      "enabled": true,
      "working_directory": "C:\\AI\\SON",
      "environment_refs": [],
      "startup_timeout": 15.0,
      "request_timeout": 30.0,
      "max_reconnect_attempts": 3,
      "reconnect_backoff_base": 1.5,
      "risk_overrides": {
        "delete_file": "HIGH",
        "write_file": "MEDIUM"
      }
    },
    {
      "id": "github",
      "name": "Remote GitHub MCP Gateway",
      "transport": "streamable_http",
      "url": "https://api.example.com/mcp/github",
      "enabled": false,
      "environment_refs": ["GITHUB_TOKEN"],
      "startup_timeout": 10.0,
      "request_timeout": 20.0,
      "max_reconnect_attempts": 3,
      "reconnect_backoff_base": 2.0,
      "risk_overrides": {}
    }
  ]
}
```

---

## 5. Security & Isolation Controls

| Security Vector | Mitigation Strategy | Enforcement Mechanism |
|---|---|---|
| **Subprocess Environment Leakage** | Strips sensitive host env vars (`OPENAI_API_KEY`, tokens, local secrets). | `SAFE_CHILD_ENV_VARS` filter in `MCPConfigManager.build_child_env()` |
| **Indirect Prompt Injection** | External outputs wrapped in passive boundary tags; instructions neutralized. | `wrap_untrusted_content()` in `core/security/sanitizer.py` |
| **Unbounded Remote Schemas** | Prevents DoS or recursion overflows from deeply nested schemas. | `MAX_SCHEMA_DEPTH = 5` in `SchemaBridge.json_schema_to_pydantic()` |
| **Destructive Tool Execution** | High-risk tools require explicit human approval via cryptographic tokens. | `PolicyEngine` & `ApprovalManager` gate before dispatch |
| **Server Crash Cascade** | Crashing servers do not freeze or crash SON or affect other servers. | Server-level try/except, state isolation, and per-server locks in `MCPManager` |
| **Blind Retries on Destructive Calls** | Avoids duplicating state-altering or destructive remote actions. | Fail-fast on execution error without auto-retrying tool invocation |

---

## 6. Verification & Test Coverage

The Phase 3 MCP subsystem is backed by 8 dedicated test suites in `tests/mcp/` covering 30 test cases:

1. `test_mcp_client.py`: stdio connection, HTTP streaming, tool listing, timeout enforcement, protocol errors.
2. `test_mcp_manager.py`: multi-server status snapshots, connect/disconnect lifecycle, failure isolation.
3. `test_mcp_lifecycle.py`: state machine transitions, backoff calculation, retry exhaustion.
4. `test_mcp_schema_bridge.py`: schema-to-Pydantic parsing, arrays, enums, nested models, max depth rejection.
5. `test_mcp_tool_adapter.py`: risk heuristic classification, DefensiveToolRegistry registration, output wrapper.
6. `test_mcp_security.py`: child environment sanitization, high-risk approval gating, prompt injection neutralizing.
7. `test_mcp_recovery.py`: crash recovery without supervisor failure, bounded reconnects, non-idempotent protections.
8. `test_mcp_integration.py`: end-to-end integration via `HostAgent.route_execution()`, policy checks, and audit logging.

**Test Results**:
- `tests/mcp/`: **30/30 passed** (100%)
- Core regression (`tests/execution/`, `tests/test_host_agent.py`, `tests/test_secure_tool_execution.py`): **110/110 passed** (100%)
- .NET WPF desktop suite (`dotnet test SON.sln`): **18/18 passed** (100%)
