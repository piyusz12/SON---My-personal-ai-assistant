# SON V3 — MCP Integration Setup Guide

SON supports **stdio**, **Streamable HTTP**, and **SSE** Model Context Protocol (`rmcp` v3.12) servers without making remote connectivity mandatory for startup.

## 1. Configuration File (`config/mcp_servers.json`)

```json
[
  {
    "id": "filesystem_local",
    "name": "Local Workspace Filesystem",
    "transport": "stdio",
    "enabled": false,
    "command": "npx.cmd",
    "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:\\AI\\SON"],
    "startup_timeout": 15.0,
    "request_timeout": 30.0,
    "max_reconnect_attempts": 2,
    "risk_overrides": {
      "write_file": "HIGH"
    }
  },
  {
    "id": "docs_remote",
    "name": "Internal Docs MCP",
    "transport": "streamable_http",
    "enabled": false,
    "url": "http://127.0.0.1:8080/mcp",
    "startup_timeout": 15.0,
    "request_timeout": 30.0
  }
]
```

## 2. Built-In Security Guarantees

1. **Sanitized Environment (`stdio`):** Clears ambient secrets (`E2B_API_KEY`, tokens) before spawning child MCP processes (`SAFE_CHILD_ENV_VARS` only unless explicitly referenced in `environment_refs`).
2. **Schema Depth Validation:** Rejects deeply nested/malformed JSON input schemas (`validate_mcp_input_schema`).
3. **Untrusted Output Fencing:** Wraps all returned MCP tool results inside `<untrusted_external_content type="mcp_tool_output" ...>`.
4. **Crash & Disconnect Isolation:** Server failures transition strictly to `ServerLifecycleState::Error` without taking down `son-backend.exe`.
