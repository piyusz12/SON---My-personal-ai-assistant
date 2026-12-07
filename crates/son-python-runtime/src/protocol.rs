//! Versioned length-prefixed JSON protocol (`v1.0`) for Rust-to-Python worker IPC.
//!
//! # Framing
//! Every frame on stdin/stdout uses a 4-byte unsigned big-endian payload length followed
//! immediately by UTF-8 JSON bytes. Frames larger than `max_bytes` fail closed before allocation.

use crate::error::PythonRuntimeError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Authoritative wire protocol version checked at worker startup and per-response.
pub const PROTOCOL_VERSION: &str = "1.0";
/// Hard global upper cap (16 MiB) preventing unbounded heap growth on malformed frames.
pub const MAX_PROTOCOL_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Execution budget attached to every worker request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerBudgetPayload {
    pub max_output_bytes: usize,
    pub memory_budget_mb: u64,
    pub max_duration_ms: u64,
    pub vram_budget_mb: u64,
}

/// Scoped capability permissions passed alongside every request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerPermissionsPayload {
    pub allowed_roots: Vec<String>,
    pub allowed_write_roots: Vec<String>,
    pub allowed_file_formats: Vec<String>,
    pub allow_network: bool,
    pub allow_subprocess: bool,
    pub required_models: Vec<String>,
}

/// Canonical Rust -> Python request envelope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerRequest {
    pub protocol_version: String,
    pub request_id: String,
    pub worker_id: String,
    pub operation: String,
    pub correlation_id: String,
    pub deadline_ms: u64,
    pub arguments: Value,
    pub resource_budget: WorkerBudgetPayload,
    pub capability_permissions: WorkerPermissionsPayload,
}

/// Execution verdict reported inside a `WorkerResponse`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerExecutionStatus {
    Ok,
    Error,
    Cancelled,
    Unavailable,
}

/// Canonical Python -> Rust response envelope (treated as untrusted until validated).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerResponse {
    pub protocol_version: String,
    pub request_id: String,
    pub worker_id: String,
    pub status: WorkerExecutionStatus,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error_category: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub duration_ms: f64,
    #[serde(default)]
    pub metadata: Value,
}

/// Writes a 4-byte BE length-prefixed JSON payload after checking `max_bytes`.
pub async fn write_framed_json<W, T>(
    writer: &mut W,
    value: &T,
    max_bytes: usize,
) -> Result<(), PythonRuntimeError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let capped = max_bytes.min(MAX_PROTOCOL_FRAME_BYTES);
    let payload = serde_json::to_vec(value)
        .map_err(|e| PythonRuntimeError::InvalidRequest(format!("serialize error: {e}")))?;
    if payload.len() > capped {
        return Err(PythonRuntimeError::MessageTooLarge {
            bytes: payload.len(),
            limit: capped,
        });
    }
    let len_u32 =
        u32::try_from(payload.len()).map_err(|_| PythonRuntimeError::MessageTooLarge {
            bytes: payload.len(),
            limit: capped,
        })?;
    writer.write_all(&len_u32.to_be_bytes()).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads and validates a single length-prefixed JSON response, enforcing `max_bytes`.
pub async fn read_framed_response<R>(
    reader: &mut R,
    expected_worker_id: &str,
    expected_request_id: &str,
    max_bytes: usize,
) -> Result<WorkerResponse, PythonRuntimeError>
where
    R: AsyncRead + Unpin,
{
    let capped = max_bytes.min(MAX_PROTOCOL_FRAME_BYTES);
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let frame_len = u32::from_be_bytes(len_buf) as usize;
    if frame_len == 0 {
        return Err(PythonRuntimeError::InvalidResponse {
            worker_id: expected_worker_id.to_string(),
            reason: "received empty 0-byte protocol frame".to_string(),
        });
    }
    if frame_len > capped {
        return Err(PythonRuntimeError::MessageTooLarge {
            bytes: frame_len,
            limit: capped,
        });
    }

    let mut payload = vec![0u8; frame_len];
    reader.read_exact(&mut payload).await?;

    let resp: WorkerResponse =
        serde_json::from_slice(&payload).map_err(|e| PythonRuntimeError::InvalidResponse {
            worker_id: expected_worker_id.to_string(),
            reason: format!("malformed response JSON: {e}"),
        })?;

    validate_worker_response(&resp, expected_worker_id, expected_request_id)?;
    Ok(resp)
}

/// Validates version, correlation (`request_id`), and sender (`worker_id`) on an untrusted response.
pub fn validate_worker_response(
    resp: &WorkerResponse,
    expected_worker_id: &str,
    expected_request_id: &str,
) -> Result<(), PythonRuntimeError> {
    if resp.protocol_version != PROTOCOL_VERSION {
        return Err(PythonRuntimeError::ProtocolVersionMismatch {
            expected: PROTOCOL_VERSION.to_string(),
            actual: resp.protocol_version.clone(),
        });
    }
    if resp.worker_id != expected_worker_id {
        return Err(PythonRuntimeError::InvalidResponse {
            worker_id: expected_worker_id.to_string(),
            reason: format!(
                "worker_id mismatch: expected '{expected_worker_id}', got '{}'",
                resp.worker_id
            ),
        });
    }
    if resp.request_id != expected_request_id {
        return Err(PythonRuntimeError::InvalidResponse {
            worker_id: expected_worker_id.to_string(),
            reason: format!(
                "request_id correlation mismatch: expected '{expected_request_id}', got '{}'",
                resp.request_id
            ),
        });
    }
    Ok(())
}
