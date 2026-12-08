//! Canonical wire and domain contracts shared across Rust IPC, C# WPF, CLI, Voice, and Automation.
//!
//! Role in SON architecture:
//! - Defines `InterfaceRequest` / `InterfaceResponse` (internal orchestration contract)
//!   and `IpcMessageEnvelope` / `IpcResponseEnvelope` / `HandshakePayload` (wire contract
//!   matching `SON.Desktop/Models/IpcMessages.cs`).
//! - Enforces the client interface allowlist (`VALID_INTERFACE_IDENTIFIERS`) at the
//!   untrusted boundary before requests reach `HostAgent` or `SonOrchestrator`.
//!
//! Crucial invariants:
//! - Empty `user_id` or unknown `interface` identifiers are rejected immediately via
//!   `InterfaceRequest::validate`.
//! - Enum serialization uses `snake_case` (e.g. `PendingApproval` -> `"pending_approval"`)
//!   for exact parity with Python and C# clients.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use uuid::Uuid;

/// Exact set of authorized client interface identifiers (matches `core/interfaces/contract.py`).
pub const VALID_INTERFACE_IDENTIFIERS: &[&str] = &[
    "cli",
    "voice",
    "desktop",
    "desktop_gui",
    "whatsapp",
    "automation",
    "brain",
    "core_brain",
    "api",
    "router",
    "internet_agent",
    "desktop_agent",
    "test",
];

/// Contract validation errors raised when untrusted input violates schema invariants.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ContractError {
    #[error("Security Error: Unknown or unauthorized interface identifier: '{0}'.")]
    InvalidInterface(String),

    #[error("User ID must be a non-empty, authenticated identity string.")]
    EmptyUserId,

    #[error("IPC envelope missing required 'action' field.")]
    MissingAction,
}

fn current_epoch_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4().simple())
}

/// Known interface surface enum matching `InterfaceType` in Python.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceType {
    Cli,
    Voice,
    Desktop,
    DesktopGui,
    Whatsapp,
    Automation,
    Brain,
    Api,
}

/// Execution outcome status returned to all clients (matches `OrchestrationStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationStatus {
    Success,
    PendingApproval,
    AwaitingApproval,
    Denied,
    Blocked,
    Cancelled,
    Timeout,
    ValidationError,
    AuthenticationError,
    ToolError,
    SandboxError,
    InternalError,
    Error,
}

/// Real-time incremental chat streaming event emitted over IPC (`SON V5.1`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatStreamWireEvent {
    Phase {
        label: String,
    },
    TextDelta {
        text: String,
    },
    ToolCallStart {
        name: String,
    },
    ToolResult {
        tool_name: String,
        success: bool,
        preview: String,
    },
    Metadata {
        provider_id: String,
        model: String,
        is_local: bool,
        assistant_name: String,
        operating_mode: String,
        estimated_cost_usd: Option<f64>,
    },
    Error {
        message: String,
    },
    Completed {
        status: OrchestrationStatus,
        duration_ms: f64,
    },
}

/// Normalized outcome for a single tool invocation (matches `ToolResultItem` / `ActionResult`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ActionResult {
    pub success: bool,
    #[serde(default)]
    pub output: String,
    pub tool_name: String,
    #[serde(default)]
    pub requires_approval: bool,
    #[serde(default)]
    pub approval_id: Option<String>,
    #[serde(default = "default_risk_tier")]
    pub risk_tier: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub execution_metadata: BTreeMap<String, Value>,
}

fn default_risk_tier() -> String {
    "low".to_string()
}

/// Normalized inbound request shared across CLI, WPF Desktop, Voice, and WhatsApp surfaces.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InterfaceRequest {
    #[serde(default = "default_req_id")]
    pub request_id: String,
    #[serde(default = "default_user_id")]
    pub user_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default = "default_interface")]
    pub interface: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub message: String,
    #[serde(default = "current_epoch_secs")]
    pub timestamp: f64,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

fn default_req_id() -> String {
    new_id("req")
}

fn default_user_id() -> String {
    "primary_user".to_string()
}

fn default_interface() -> String {
    "cli".to_string()
}

impl InterfaceRequest {
    /// Construct and validate a normalized `InterfaceRequest`.
    pub fn new(
        user_id: impl Into<String>,
        interface: impl Into<String>,
        message: impl Into<String>,
    ) -> Result<Self, ContractError> {
        let req = Self {
            request_id: default_req_id(),
            user_id: user_id.into(),
            session_id: None,
            interface: interface.into(),
            conversation_id: None,
            message: message.into(),
            timestamp: current_epoch_secs(),
            metadata: BTreeMap::new(),
        };
        req.validate()?;
        Ok(req)
    }

    /// Enforce interface allowlist and non-empty authenticated identity invariants.
    pub fn validate(&self) -> Result<(), ContractError> {
        let clean_uid = self.user_id.trim();
        if clean_uid.is_empty() {
            return Err(ContractError::EmptyUserId);
        }
        let clean_iface = self.interface.trim().to_ascii_lowercase();
        if !VALID_INTERFACE_IDENTIFIERS.contains(&clean_iface.as_str()) {
            return Err(ContractError::InvalidInterface(self.interface.clone()));
        }
        Ok(())
    }
}

/// Normalized outbound response returned to all client interfaces.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InterfaceResponse {
    pub request_id: String,
    pub status: OrchestrationStatus,
    #[serde(default)]
    pub response_text: String,
    #[serde(default)]
    pub tool_results: Vec<ActionResult>,
    #[serde(default)]
    pub pending_approval: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub execution_metadata: BTreeMap<String, Value>,
}

/// Length-prefixed Named Pipe wire request envelope matching `SON.Desktop/Models/IpcMessages.cs`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IpcMessageEnvelope {
    #[serde(default = "default_proto_version")]
    pub protocol_version: String,
    #[serde(default = "default_msg_id")]
    pub message_id: String,
    #[serde(default = "default_req_id")]
    pub request_id: String,
    #[serde(default = "default_msg_type_req")]
    pub message_type: String,
    #[serde(default)]
    pub action: String,
    #[serde(default = "current_epoch_secs")]
    pub timestamp: f64,
    #[serde(default)]
    pub payload: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
}

fn default_proto_version() -> String {
    "1.0".to_string()
}

fn default_msg_id() -> String {
    new_id("msg")
}

fn default_msg_type_req() -> String {
    "REQUEST".to_string()
}

/// Wire response envelope matching `IpcResponseEnvelope` in C# WPF.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IpcResponseEnvelope {
    pub protocol_version: String,
    pub message_id: String,
    pub request_id: String,
    pub message_type: String,
    pub action: String,
    pub timestamp: f64,
    pub payload: Value,
    pub error: Option<String>,
}

impl IpcResponseEnvelope {
    /// Construct a successful `RESPONSE` envelope correlating `request_id` and `action`.
    pub fn ok(request_id: impl Into<String>, action: impl Into<String>, payload: Value) -> Self {
        Self {
            protocol_version: "1.0".to_string(),
            message_id: new_id("msg_resp"),
            request_id: request_id.into(),
            message_type: "RESPONSE".to_string(),
            action: action.into(),
            timestamp: current_epoch_secs(),
            payload,
            error: None,
        }
    }

    /// Construct an error `RESPONSE` envelope preserving the correlated `request_id` and `action`.
    pub fn err(
        request_id: impl Into<String>,
        action: impl Into<String>,
        error: impl Into<String>,
        payload: Value,
    ) -> Self {
        Self {
            protocol_version: "1.0".to_string(),
            message_id: new_id("msg_resp"),
            request_id: request_id.into(),
            message_type: "RESPONSE".to_string(),
            action: action.into(),
            timestamp: current_epoch_secs(),
            payload,
            error: Some(error.into()),
        }
    }
}

/// Handshake request payload sent by `SON.Desktop`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandshakePayload {
    #[serde(default = "default_client_version")]
    pub client_version: String,
    #[serde(default = "default_client_type")]
    pub client_type: String,
    #[serde(default = "default_primary_wpf_user")]
    pub requested_user_id: String,
    #[serde(default)]
    pub auth_token: Option<String>,
}

fn default_client_version() -> String {
    "1.0.0".to_string()
}

fn default_client_type() -> String {
    "wpf_desktop".to_string()
}

fn default_primary_wpf_user() -> String {
    "usr_primary".to_string()
}

/// Handshake response payload matching `HandshakeResult` in C#.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandshakeResult {
    pub status: String,
    pub user_id: String,
    pub session_id: String,
    pub server_version: String,
    pub active_model: String,
    pub features_enabled: Vec<String>,
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn validates_known_and_rejects_unknown_interfaces() {
        let req = InterfaceRequest::new("usr_primary", "desktop", "hello").expect("valid");
        assert_eq!(req.interface, "desktop");

        let err = InterfaceRequest::new("usr_primary", "untrusted_rpc", "hello")
            .expect_err("must reject unknown interface");
        assert!(matches!(err, ContractError::InvalidInterface(_)));
    }

    #[test]
    fn rejects_empty_user_id() {
        let err = InterfaceRequest::new("   ", "cli", "hello").expect_err("must reject empty user");
        assert_eq!(err, ContractError::EmptyUserId);
    }

    #[test]
    fn deserializes_csharp_ipc_envelope_json() {
        let raw = r#"{
            "protocol_version": "1.0",
            "message_id": "msg_123",
            "request_id": "req_456",
            "message_type": "REQUEST",
            "action": "handshake",
            "timestamp": 1731198420.5,
            "payload": {
                "client_version": "3.0.0",
                "client_type": "wpf_desktop",
                "requested_user_id": "usr_primary",
                "auth_token": null
            },
            "error": null
        }"#;

        let env: IpcMessageEnvelope = serde_json::from_str(raw).expect("parse envelope");
        assert_eq!(env.action, "handshake");
        assert_eq!(env.request_id, "req_456");

        let payload_val = env.payload.expect("payload");
        let hs: HandshakePayload = serde_json::from_value(payload_val).expect("parse handshake");
        assert_eq!(hs.requested_user_id, "usr_primary");
        assert_eq!(hs.client_type, "wpf_desktop");
    }

    #[test]
    fn serializes_orchestration_status_lowercase_snake_case() {
        let s = serde_json::to_string(&OrchestrationStatus::PendingApproval).expect("json");
        assert_eq!(s, "\"pending_approval\"");
    }
}
