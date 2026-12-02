pub mod automation_handlers;
pub mod computer_use_handlers;
pub mod diagnostics;
pub mod dispatcher;
pub mod http_api;
pub mod named_pipe;
pub mod websocket;
pub mod workflow_handlers;

pub use dispatcher::ProtocolDispatcher;
pub use http_api::{serve_http, serve_http_listener};
pub use named_pipe::{active_pipe_connections, serve_named_pipe, NamedPipeError};
pub use websocket::{active_ws_connections, serve_websocket};

pub fn active_ipc_connections() -> usize {
    active_pipe_connections() + active_ws_connections()
}
