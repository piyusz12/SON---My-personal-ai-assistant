# IPC & Cross-Component QA Test Results (Phase 8)

- **Transports:** Windows Named Pipe (`\\.\pipe\son_desktop_ipc`), WebSocket (`127.0.0.1:8765`), HTTP (`127.0.0.1:8766`).
- **Status:** **PASS**

## Verified Test Coverage

1. **Named Pipe Auth, Framing, Streaming & Cancellation (`son-ipc::named_pipe::tests`, `qa_system_validation`):**
   - Constant-time `SON_IPC_TOKEN` enforcement on `handshake` (`"auth_token"`): unauthenticated calls and invalid tokens fail closed (`UNAUTHORIZED`).
   - Oversized length prefix (> `max_message_bytes`, tested at `128 KiB > 64 KiB`) closes only the offending client stream cleanly without interrupting server availability.
   - Real streaming chat deltas (`chat_stream_start` / `chat_stream_next`) and mid-stream cancellation (`chat_stream_cancel`) over live Windows Named Pipes.
   - **50-Request Authenticated Roundtrip Latency Benchmark:** `p50 = 0.085 ms`, `p95 = 0.126 ms`, `max = 0.442 ms`.
2. **WPF Pooled Named Pipe Client (`SON.Desktop.Tests::V46UiTests::Test29`):**
   - Proved 4-slot concurrent `NamedPipeClientStream` pooling dispatches 4 slow IPC requests simultaneously without head-of-line blocking behind a single request.
3. **HTTP & WebSocket Transport Tests (`tests/ipc/ipc_transport_tests.rs`, `tests/security/security_hardening_tests.rs`):**
   - Verified bearer token enforcement and authenticated request dispatch over HTTP (`POST /ipc`) and Named Pipe.
4. **Live End-to-End WPF <-> Rust Process Pairing (`SON.Desktop.exe --visual-qa-dir`):**
   - Release `SON.Desktop.exe` spawned `son-backend.exe` via `WinJobObject`, wrote ephemeral `.ipc_session_token`, authenticated `usr_primary`, hydrated 15 live workspaces over Named Pipe, and shut down cleanly with `ExitCode=0`.
