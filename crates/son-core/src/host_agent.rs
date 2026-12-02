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

    pub async fn handle_request(&self, req: InterfaceRequest) -> InterfaceResponse {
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
