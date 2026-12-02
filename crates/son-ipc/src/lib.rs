pub mod automation_handlers;
pub mod computer_use_handlers;
pub mod dispatcher;
pub mod http_api;
pub mod named_pipe;
pub mod websocket;
pub mod workflow_handlers;

pub use dispatcher::ProtocolDispatcher;
pub use http_api::{serve_http, serve_http_listener};
pub use named_pipe::{serve_named_pipe, NamedPipeError};
pub use websocket::serve_websocket;
