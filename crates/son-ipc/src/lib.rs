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
pub mod live_handlers;
pub mod multi_app_handlers;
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

/// Shared trimmed non-empty string field accessor across IPC sub-dispatchers.
pub(crate) fn str_opt<'a>(val: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    val.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Validates HTTP/WebSocket `Host` and optional `Origin` headers to defend local loopback
/// endpoints against DNS rebinding and browser cross-origin CSRF / CSWSH attacks.
pub(crate) fn validate_local_http_headers(
    host_header: Option<&str>,
    origin_header: Option<&str>,
) -> Result<(), &'static str> {
    if let Some(host) = host_header {
        let host_clean = strip_optional_port(host.trim()).to_ascii_lowercase();
        if !is_loopback_host_name(&host_clean) {
            return Err("Forbidden: non-loopback Host header rejected.");
        }
    }
    if let Some(origin) = origin_header {
        let origin_trimmed = origin.trim();
        let after_scheme = origin_trimmed
            .strip_prefix("http://")
            .or_else(|| origin_trimmed.strip_prefix("https://"))
            .ok_or("Forbidden: non-HTTP Origin header rejected.")?;
        let host_port = after_scheme.split('/').next().unwrap_or_default();
        let host_clean = strip_optional_port(host_port).to_ascii_lowercase();
        if !is_loopback_host_name(&host_clean) {
            return Err("Forbidden: untrusted cross-origin request rejected.");
        }
    }
    Ok(())
}

fn strip_optional_port(host_port: &str) -> &str {
    if host_port.starts_with('[') {
        host_port
            .find(']')
            .map(|end| &host_port[..=end])
            .unwrap_or(host_port)
    } else if host_port.matches(':').count() == 1 {
        host_port.split(':').next().unwrap_or(host_port)
    } else {
        host_port
    }
}

fn is_loopback_host_name(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}
