//! SON IPC transport and protocol routing layer (`son-ipc`).
//!
//! Exposes three local transports — Windows Named Pipes (`named_pipe`),
//! WebSocket (`websocket`), and HTTP/JSON (`http_api`) — all funneling
//! `IpcMessageEnvelope` requests into `ProtocolDispatcher` backed by `HostAgent`.
//! Also hosts domain-specific sub-dispatchers (`workflow_handlers`,
//! `automation_handlers`, `computer_use_handlers`) and sanitized support bundle
//! generation (`diagnostics`).

pub mod automation_handlers;
pub mod computer_use_handlers;
pub mod diagnostics;
pub mod dispatcher;
pub mod http_api;
pub mod named_pipe;
pub mod python_handlers;
pub mod v5_handlers;
pub mod websocket;
pub mod workflow_handlers;

pub use dispatcher::ProtocolDispatcher;
pub use http_api::{serve_http, serve_http_listener};
pub use named_pipe::{active_pipe_connections, serve_named_pipe, NamedPipeError};
pub use websocket::{active_ws_connections, serve_websocket};

/// Returns the combined number of currently active Named Pipe and WebSocket IPC connections.
pub fn active_ipc_connections() -> usize {
    active_pipe_connections() + active_ws_connections()
}
