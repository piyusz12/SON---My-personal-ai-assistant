//! Unified request-ingestion facade guarding `SonOrchestrator`.
//!
//! Role in SON architecture:
//! - Single entrypoint invoked by `son-backend` CLI/REPL and `son-ipc` `ProtocolDispatcher`
//!   (Named Pipe, WebSocket, HTTP).
//! - Validates `InterfaceRequest`, constructs a verified `SecurityContext` via
//!   `build_context_for_request`, emits `EventType::RequestReceived` on `EventBus`,
//!   and forwards execution to `SonOrchestrator::process_request`.
//!
//! Crucial invariants:
//! - Never forwards unvalidated requests or untrusted interface identifiers into
//!   `SonOrchestrator`; validation and auth failures return typed `InterfaceResponse`
//!   statuses (`ValidationError`, `AuthenticationError`) cleanly without panicking.

use crate::contracts::{InterfaceRequest, InterfaceResponse, OrchestrationStatus};
use crate::orchestrator::{build_context_for_request, SonOrchestrator};
use serde_json::json;
use son_runtime::EventType;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Single central orchestration authority unifying CLI, WPF Desktop, Floating Companion,
/// Voice, WhatsApp, and future Mobile interfaces across one validated pipeline.
#[derive(Debug, Clone)]
pub struct HostAgent {
    pub orchestrator: Arc<SonOrchestrator>,
}

impl HostAgent {
    pub fn new(orchestrator: Arc<SonOrchestrator>) -> Self {
        Self { orchestrator }
    }

    /// Validate inbound request, mint/verify `SecurityContext`, emit telemetry, and orchestrate execution.
    pub async fn handle_request(&self, req: InterfaceRequest) -> InterfaceResponse {
        // Gate 1: schema & interface allowlist validation at the untrusted boundary.
        if let Err(err) = req.validate() {
            return InterfaceResponse {
                request_id: req.request_id,
                status: OrchestrationStatus::ValidationError,
                response_text: err.to_string(),
                tool_results: Vec::new(),
                pending_approval: None,
                error: Some(err.to_string()),
                execution_metadata: BTreeMap::new(),
            };
        }

        // Gate 2: bind caller identity/session into a trusted SecurityContext before running any tools.
        let sec_ctx = match build_context_for_request(&self.orchestrator, &req) {
            Ok(c) => c,
            Err(err) => {
                return InterfaceResponse {
                    request_id: req.request_id,
                    status: OrchestrationStatus::AuthenticationError,
                    response_text: err.clone(),
                    tool_results: Vec::new(),
                    pending_approval: None,
                    error: Some(err),
                    execution_metadata: BTreeMap::new(),
                };
            }
        };

        let mut evt_payload = BTreeMap::new();
        evt_payload.insert("interface".to_string(), json!(req.interface));
        evt_payload.insert("user_id".to_string(), json!(sec_ctx.canonical_user_id));
        self.orchestrator.events.publish(
            EventType::RequestReceived,
            "host_agent",
            evt_payload,
            Some(sec_ctx.session_id.clone()),
            Some(req.request_id.clone()),
        );

        self.orchestrator.process_request(&req, sec_ctx).await
    }

    /// Validates caller boundaries and spawns an asynchronous streaming orchestration turn,
    /// returning its `stream_id` (`req.request_id`) immediately for incremental IPC polling/cancellation.
    pub fn start_streaming_request(
        &self,
        req: InterfaceRequest,
    ) -> Result<String, Box<InterfaceResponse>> {
        if let Err(err) = req.validate() {
            return Err(Box::new(InterfaceResponse {
                request_id: req.request_id,
                status: OrchestrationStatus::ValidationError,
                response_text: err.to_string(),
                tool_results: Vec::new(),
                pending_approval: None,
                error: Some(err.to_string()),
                execution_metadata: BTreeMap::new(),
            }));
        }

        let sec_ctx = match build_context_for_request(&self.orchestrator, &req) {
            Ok(c) => c,
            Err(err) => {
                return Err(Box::new(InterfaceResponse {
                    request_id: req.request_id,
                    status: OrchestrationStatus::AuthenticationError,
                    response_text: err.clone(),
                    tool_results: Vec::new(),
                    pending_approval: None,
                    error: Some(err),
                    execution_metadata: BTreeMap::new(),
                }));
            }
        };

        let mut evt_payload = BTreeMap::new();
        evt_payload.insert("interface".to_string(), json!(req.interface));
        evt_payload.insert("user_id".to_string(), json!(sec_ctx.canonical_user_id));
        self.orchestrator.events.publish(
            EventType::RequestReceived,
            "host_agent",
            evt_payload,
            Some(sec_ctx.session_id.clone()),
            Some(req.request_id.clone()),
        );

        let stream_id = req.request_id.clone();
        let (session, cancel) = self.orchestrator.register_stream_session(&stream_id);
        let orch = Arc::clone(&self.orchestrator);
        tokio::spawn(async move {
            let resp = orch
                .process_request_with_stream(&req, sec_ctx, Some(Arc::clone(&session)), cancel)
                .await;
            session.finish(resp);
        });
        Ok(stream_id)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use son_config::SonConfig;
    use son_runtime::EventBus;

    #[tokio::test]
    async fn host_agent_executes_fast_path_commands_via_unified_pipeline() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
        let events = Arc::new(EventBus::new(64));
        let orch = SonOrchestrator::bootstrap(cfg, events).unwrap();
        let agent = HostAgent::new(orch);

        let bad = InterfaceRequest {
            interface: "rogue_surface".to_string(),
            ..InterfaceRequest::new("dad", "cli", "hello").unwrap()
        };
        let bad_resp = agent.handle_request(bad).await;
        assert_eq!(bad_resp.status, OrchestrationStatus::ValidationError);

        let sys_req = InterfaceRequest::new("dad", "desktop", "system info").unwrap();
        let sys_resp = agent.handle_request(sys_req).await;
        assert_eq!(sys_resp.status, OrchestrationStatus::Success);
        assert_eq!(sys_resp.tool_results.len(), 1);
        assert!(sys_resp.tool_results[0].success);
    }
}
