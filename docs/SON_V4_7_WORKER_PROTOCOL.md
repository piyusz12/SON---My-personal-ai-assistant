# SON V4.7 — Worker Communication Protocol (`v1.0`)

## 1. Transport & Framing
- **Channel:** Private anonymous OS `stdin` / `stdout` pipes owned exclusively by `LiveWorkerProcess`. `stderr` carries scrubbed JSON diagnostic logs only.
- **Channel Isolation Guard:** Before handling any request, Python's `common/protocol.py` captures `sys.stdout.buffer` privately and redirects `sys.stdout = sys.stderr` so stray `print()` calls can never corrupt protocol frames.
- **Framing:** `[4-byte unsigned big-endian payload length][UTF-8 JSON payload]`
- **Global Max Frame Size:** `16 MiB` (`MAX_PROTOCOL_FRAME_BYTES = 16 * 1024 * 1024`), bounded further per worker via `limits.max_input_bytes` and `limits.max_output_bytes`.

## 2. Schemas
JSON Schemas live in [python/schemas/](file:///C:/AI/SON/python/schemas):
- `worker_manifest.schema.json`
- `worker_request.schema.json`
- `worker_response.schema.json`

### Request (`WorkerRequest`)
```json
{
  "protocol_version": "1.0",
  "request_id": "py_...",
  "worker_id": "document_worker",
  "operation": "extract_text",
  "correlation_id": "wf_...",
  "deadline_ms": 30000,
  "arguments": { "path": "..." },
  "resource_budget": {
    "max_output_bytes": 4194304,
    "memory_budget_mb": 512,
    "max_duration_ms": 30000,
    "vram_budget_mb": 0
  },
  "capability_permissions": {
    "allowed_roots": ["C:\\AI\\SON\\data"],
    "allowed_write_roots": [],
    "allowed_file_formats": [".pdf", ".docx", ".txt"],
    "allow_network": false,
    "allow_subprocess": false,
    "required_models": []
  }
}
```

### Internal Control Operations (Reserved Prefix `__`)
- `__handshake__`: Validates protocol version `1.0`, worker identity, Python version, and installed dependencies. Blocked from direct external tool calls.
- `__health__`: Liveness and working-set memory check.
- `__shutdown__`: Requests clean exit before `WinJobObject::terminate_all`.

### Response (`WorkerResponse`)
```json
{
  "protocol_version": "1.0",
  "request_id": "py_...",
  "worker_id": "document_worker",
  "status": "ok",
  "result": { "...": "..." },
  "error_category": null,
  "error_message": null,
  "duration_ms": 4.12,
  "metadata": { "rss_mb": 21.4 }
}
```
Rust rejects any response failing `protocol_version == "1.0"`, `worker_id` match, `request_id` match, or output ceiling validation, and treats all Python fields as untrusted data.
