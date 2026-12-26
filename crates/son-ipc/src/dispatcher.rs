//! Central IPC protocol router for all SON transports (Named Pipe, WebSocket, HTTP).
//!
//! Role in SON: Receives `IpcMessageEnvelope` frames from transport servers, enforces
//! `SON_IPC_TOKEN` verification (`verify_ipc_token` / `handshake`), routes core actions
//! to `HostAgent` / `SonOrchestrator` subsystems, and delegates prefixed domains
//! (`workflow.*`, `browser.*`/`computer.*`, `routine.*`/`automation.*`) to specialized handlers.
//! Invariants:
//! - Every envelope dispatch records latency and error diagnostics into `orch.diagnostics`.
//! - Sensitive actions (`system.recovery_action`, `diagnostics.export_bundle`) require explicit
//!   `confirmed: true` flags, and desktop shell execution is restricted to `ControlledShellRunner`.

use crate::automation_handlers::dispatch_automation_action;
use crate::computer_use_handlers::dispatch_computer_use_action;
use crate::diagnostics::{export_support_bundle, preview_support_bundle};
use crate::live_handlers::dispatch_live_action;
use crate::python_handlers::dispatch_python_action;
use crate::v5_handlers::dispatch_v5_action;
use crate::workflow_handlers::dispatch_workflow_action;
use chrono::Local;
use serde_json::{json, Value};
use son_core::{HostAgent, InterfaceRequest, IpcMessageEnvelope, IpcResponseEnvelope};
use son_execution::SandboxExecutionRequest;
use son_runtime::ComponentHealthState;
use son_security::audit::AuditEventInput;
use son_telemetry::{DiagnosticCategory, DiagnosticSeverity, OperationErrorClass};
use son_windows::{ControlledShellRunner, SystemMonitor};
use std::collections::BTreeMap;
use std::env;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;

/// Central Named Pipe / WebSocket / HTTP IPC protocol dispatcher backed by `HostAgent`.
#[derive(Debug, Clone)]
pub struct ProtocolDispatcher {
    pub host_agent: Arc<HostAgent>,
}

impl ProtocolDispatcher {
    pub fn new(host_agent: Arc<HostAgent>) -> Self {
        Self { host_agent }
    }

    /// Constant-time comparison against `SON_IPC_TOKEN`; returns `true` if no token is configured.
    pub fn verify_ipc_token(provided: Option<&str>) -> bool {
        // When SON_IPC_TOKEN is unset or blank, local-only IPC transports allow unauthenticated calls.
        let Ok(expected) = env::var("SON_IPC_TOKEN") else {
            return true;
        };
        if expected.trim().is_empty() {
            return true;
        }
        let candidate = provided.unwrap_or_default().trim();
        // Constant-time byte comparison prevents timing side-channel leaks on the IPC secret.
        bool::from(candidate.as_bytes().ct_eq(expected.trim().as_bytes()))
    }

    /// Dispatches an `IpcMessageEnvelope`, wrapping errors into an envelope and logging slow/failed calls.
    pub async fn dispatch_envelope(&self, req: IpcMessageEnvelope) -> IpcResponseEnvelope {
        let payload = req.payload.unwrap_or_else(|| json!({}));
        let request_id = req.request_id.clone();
        let t0 = Instant::now();

        let (result_payload, error) =
            match self.route_action(&req.action, &payload, &request_id).await {
                Ok(val) => (val, None),
                Err(err_msg) => (
                    json!({ "status": "ERROR", "message": err_msg }),
                    Some(err_msg),
                ),
            };

        // Emit diagnostic telemetry for failed calls or slow IPC operations (>= 1000 ms).
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        if let Some(ref err_msg) = error {
            self.host_agent.orchestrator.diagnostics.record(
                DiagnosticSeverity::Warn,
                DiagnosticCategory::Error,
                "ipc",
                Some(request_id.clone()),
                None,
                None,
                &req.action,
                elapsed_ms,
                "error",
                OperationErrorClass::Transient,
                err_msg,
            );
        } else if elapsed_ms >= 1000.0 {
            self.host_agent.orchestrator.diagnostics.record(
                DiagnosticSeverity::Warn,
                DiagnosticCategory::SlowOperation,
                "ipc",
                Some(request_id.clone()),
                None,
                None,
                &req.action,
                elapsed_ms,
                "ok",
                OperationErrorClass::None,
                format!("Slow IPC call '{}'", req.action),
            );
        }

        let mut resp = IpcResponseEnvelope::ok(&request_id, &req.action, result_payload);
        resp.error = error;
        resp
    }

    /// Routes an IPC `action` string to the appropriate orchestrator or sub-handler.
    async fn route_action(
        &self,
        action: &str,
        payload: &Value,
        request_id: &str,
    ) -> Result<Value, String> {
        let orch = &self.host_agent.orchestrator;
        match action {
            "ping" => Ok(json!({
                "status": "PONG",
                "server_time": epoch_secs(),
                "version": "3.0.0",
                "engine": "rust",
            })),

            "handshake" => {
                let client_version = str_field(payload, "client_version").unwrap_or("1.0.0");
                let client_type = str_field(payload, "client_type").unwrap_or("wpf_desktop");
                let requested_user =
                    str_field(payload, "requested_user_id").unwrap_or("usr_primary");

                // Validate auth_token in constant time and audit-log denied handshakes.
                if let Ok(expected_token) = env::var("SON_IPC_TOKEN") {
                    if !expected_token.is_empty() {
                        let provided = str_field(payload, "auth_token").unwrap_or_default();
                        let matches: bool =
                            provided.as_bytes().ct_eq(expected_token.as_bytes()).into();
                        if !matches {
                            let mut details = BTreeMap::new();
                            details.insert("client_type".to_string(), json!(client_type));
                            orch.audit.log_event(AuditEventInput {
                                event_type: "DESKTOP_HANDSHAKE_DENIED",
                                actor: requested_user,
                                session_id: "",
                                request_id: Some(request_id),
                                tool_name: None,
                                arguments: None,
                                risk_level: Some("HIGH"),
                                approval_id: None,
                                status: "DENIED",
                                details,
                            });
                            return Ok(json!({
                                "status": "UNAUTHORIZED",
                                "error": "Authentication token mismatch or missing.",
                                "user_id": Value::Null,
                                "session_id": Value::Null,
                            }));
                        }
                    }
                }

                let canon_user = orch
                    .identity
                    .resolve_user_id(requested_user)
                    .unwrap_or_else(|| "usr_primary".to_string());
                orch.health.set_component_health(
                    "wpf_desktop",
                    ComponentHealthState::Healthy,
                    true,
                    true,
                    vec![client_type.to_string(), format!("v{client_version}")],
                    0.0,
                    format!("Connected ({client_type})"),
                    OperationErrorClass::None,
                    None,
                );
                let sess = orch
                    .sessions
                    .create_session(
                        &canon_user,
                        "desktop",
                        None,
                        &orch.identity,
                        Some(&orch.audit),
                    )
                    .map_err(|e| e.to_string())?;

                let mut details = BTreeMap::new();
                details.insert("client_version".to_string(), json!(client_version));
                orch.audit.log_event(AuditEventInput {
                    event_type: "DESKTOP_HANDSHAKE_ESTABLISHED",
                    actor: &canon_user,
                    session_id: &sess.session_id,
                    request_id: Some(request_id),
                    tool_name: None,
                    arguments: None,
                    risk_level: Some("LOW"),
                    approval_id: None,
                    status: "SUCCESS",
                    details,
                });

                let active_prof = orch.v5.profiles.active_profile();
                Ok(json!({
                    "status": "AUTHENTICATED",
                    "user_id": canon_user,
                    "session_id": sess.session_id,
                    "server_version": "5.0.0",
                    "active_model": orch.active_model(),
                    "active_profile_id": active_prof.profile_id,
                    "assistant_name": active_prof.identity.name,
                    "owner_display_name": active_prof.owner_display_name,
                    "operating_mode": active_prof.operating_mode,
                    "default_agent_mode": active_prof.default_agent_mode,
                    "onboarding_completed": active_prof.onboarding.completed,
                    "features_enabled": [
                        "rust_host_agent",
                        "policy_engine",
                        "approval_manager",
                        "action_executor",
                        "structured_memory",
                        "semantic_vectors",
                        "audit_logger",
                        "mcp_rmcp",
                        "piper_tts",
                        "winrt_ocr",
                        "durable_workflows_v4",
                        "v5_multi_profile",
                        "v5_multi_provider",
                        "v5_connectors",
                        "v5_skills",
                    ],
                }))
            }

            "chat_send" => {
                let prompt = str_field(payload, "prompt").unwrap_or_default().trim();
                if prompt.is_empty() {
                    return Ok(json!({ "status": "ERROR", "message": "Empty prompt provided." }));
                }
                let req = build_chat_interface_request(orch, payload, request_id)?;
                let start = Instant::now();
                let resp = self.host_agent.handle_request(req).await;
                let duration_ms = (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;

                Ok(json!({
                    "status": resp.status,
                    "response": resp.response_text,
                    "tool_results": resp.tool_results,
                    "pending_approval": resp.pending_approval,
                    "execution_metadata": resp.execution_metadata,
                    "error": resp.error,
                    "duration_ms": duration_ms,
                    "session_id": payload.get("session_id"),
                }))
            }

            "chat_stream_start" => {
                let prompt = str_field(payload, "prompt").unwrap_or_default().trim();
                if prompt.is_empty() {
                    return Ok(json!({ "status": "ERROR", "message": "Empty prompt provided." }));
                }
                let req = build_chat_interface_request(orch, payload, request_id)?;
                match self.host_agent.start_streaming_request(req) {
                    Ok(stream_id) => Ok(json!({
                        "status": "STREAMING",
                        "stream_id": stream_id,
                        "request_id": request_id,
                    })),
                    Err(resp) => {
                        let duration_ms = resp
                            .execution_metadata
                            .get("duration_ms")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(0.0);
                        Ok(json!({
                            "status": resp.status,
                            "response": resp.response_text,
                            "tool_results": resp.tool_results,
                            "pending_approval": resp.pending_approval,
                            "execution_metadata": resp.execution_metadata,
                            "error": resp.error,
                            "duration_ms": duration_ms,
                            "session_id": payload.get("session_id"),
                        }))
                    }
                }
            }

            "chat_stream_next" => {
                let stream_id = str_field(payload, "stream_id")
                    .ok_or_else(|| "stream_id is required.".to_string())?;
                let timeout_ms = payload
                    .get("timeout_ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(250);
                let (done, events, final_resp) =
                    orch.poll_stream_events(stream_id, timeout_ms).await?;
                let final_json = final_resp.map(|resp| {
                    let duration_ms = resp
                        .execution_metadata
                        .get("duration_ms")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                    json!({
                        "status": resp.status,
                        "response": resp.response_text,
                        "tool_results": resp.tool_results,
                        "pending_approval": resp.pending_approval,
                        "execution_metadata": resp.execution_metadata,
                        "error": resp.error,
                        "duration_ms": duration_ms,
                    })
                });
                Ok(json!({
                    "status": if done { "COMPLETED" } else { "STREAMING" },
                    "done": done,
                    "stream_id": stream_id,
                    "events": events,
                    "final_response": final_json,
                }))
            }

            "chat_stream_cancel" => {
                let target_id = str_field(payload, "stream_id")
                    .or_else(|| str_field(payload, "request_id"))
                    .ok_or_else(|| "stream_id or request_id is required.".to_string())?;
                let cancelled = orch.cancel_request(target_id);
                Ok(json!({
                    "status": "SUCCESS",
                    "cancelled": cancelled,
                    "stream_id": target_id,
                }))
            }

            "approval_resolve" => {
                let approval_id = str_field(payload, "approval_id")
                    .ok_or_else(|| "approval_id is required.".to_string())?;
                let approved = payload
                    .get("approved")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let actor = str_field(payload, "decision_by").unwrap_or("usr_primary");
                let canon_actor = orch
                    .identity
                    .resolve_user_id(actor)
                    .unwrap_or_else(|| "usr_primary".to_string());

                let (success, status, msg) = match orch.approvals.resolve_request(
                    approval_id,
                    approved,
                    &canon_actor,
                    &orch.identity,
                    Some(&orch.audit),
                ) {
                    Ok(_) => (
                        true,
                        if approved { "APPROVED" } else { "DENIED" },
                        "Resolved cleanly".to_string(),
                    ),
                    Err(e) => (false, "FAILED", e),
                };
                Ok(json!({
                    "status": status,
                    "approval_id": approval_id,
                    "success": success,
                    "message": msg,
                }))
            }

            "approvals_list" => {
                let pending: Vec<Value> = orch
                    .approvals
                    .list_pending()
                    .into_iter()
                    .map(|r| r.to_public_json())
                    .collect();
                Ok(json!({
                    "status": "SUCCESS",
                    "approvals": pending,
                    "count": pending.len(),
                }))
            }

            "security_status" => {
                let recent = orch.audit.get_recent_events(15);
                let pending_count = orch.approvals.pending_count();
                Ok(json!({
                    "status": "SECURE",
                    "policy_engine": "ACTIVE",
                    "approval_manager": "ACTIVE",
                    "audit_logger": "ACTIVE",
                    "sandbox_active": true,
                    "pending_approvals_count": pending_count,
                    "recent_events": recent,
                }))
            }

            "memory_list" => {
                let cat = str_field(payload, "category").map(ToOwned::to_owned);
                let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
                let mem = orch.active_memory();
                let facts = tokio::task::spawn_blocking(move || {
                    mem.structured.get_facts(cat.as_deref(), limit)
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
                Ok(json!({
                    "status": "SUCCESS",
                    "facts": facts,
                    "count": facts.len(),
                }))
            }

            "memory_add" => {
                let fact = str_field(payload, "fact")
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if fact.is_empty() {
                    return Ok(json!({ "status": "ERROR", "message": "Fact cannot be empty." }));
                }
                let cat = str_field(payload, "category").unwrap_or("general");
                let active_mem = orch.active_memory();
                // Best-effort semantic indexing: embed via Ollama first, falling back to
                // structured-only persistence if embedding fails or returns an empty vector.
                let mut semantic_stored = false;
                if let Ok(mut embs) = orch
                    .ollama
                    .embed(&orch.config.models.embed_model, std::slice::from_ref(&fact))
                    .await
                {
                    if let Some(emb) = embs.pop() {
                        if !emb.is_empty() {
                            active_mem
                                .remember_fact_with_embedding(&fact, cat, &emb)
                                .map_err(|e| e.to_string())?;
                            semantic_stored = true;
                        }
                    }
                }
                if !semantic_stored {
                    active_mem
                        .remember_fact(&fact, cat)
                        .map_err(|e| e.to_string())?;
                }
                Ok(
                    json!({ "status": "SUCCESS", "message": "Fact stored successfully.", "semantic_indexed": semantic_stored }),
                )
            }

            "memory_delete" => {
                let fact_id = payload
                    .get("id")
                    .and_then(|v| v.as_i64())
                    .ok_or_else(|| "Fact id is required.".to_string())?;
                let mem = orch.active_memory();
                let deleted =
                    tokio::task::spawn_blocking(move || mem.delete_fact_and_vector(fact_id))
                        .await
                        .map_err(|e| e.to_string())?
                        .map_err(|e| e.to_string())?;
                if deleted {
                    Ok(
                        json!({ "status": "SUCCESS", "message": format!("Fact {fact_id} deleted.") }),
                    )
                } else {
                    Ok(
                        json!({ "status": "ERROR", "message": format!("Fact {fact_id} not found.") }),
                    )
                }
            }

            "memory_search" => {
                let query = str_field(payload, "query")
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if query.is_empty() {
                    return Ok(json!({ "status": "ERROR", "message": "Query cannot be empty." }));
                }
                let col = str_field(payload, "collection")
                    .unwrap_or("facts")
                    .to_string();
                let top_k = payload.get("top_k").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
                let mut embs = orch
                    .ollama
                    .embed(
                        &orch.config.models.embed_model,
                        std::slice::from_ref(&query),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                let qvec = embs.pop().unwrap_or_default();
                let mem = orch.active_memory();
                let legacy_chroma = mem.memory_dir.join("chroma.sqlite3");
                let hits = tokio::task::spawn_blocking(move || -> Result<_, String> {
                    let mut hits = mem
                        .vectors
                        .query(&col, &qvec, top_k)
                        .map_err(|e| e.to_string())?;
                    // Backfill remaining slots from legacy read-only Chroma SQLite if available.
                    if hits.len() < top_k {
                        if let Ok(legacy) =
                            son_memory::VectorStore::search_chroma_documents_readonly(
                                legacy_chroma,
                                &query,
                                top_k - hits.len(),
                            )
                        {
                            hits.extend(legacy);
                        }
                    }
                    Ok(hits)
                })
                .await
                .map_err(|e| e.to_string())??;
                Ok(json!({ "status": "SUCCESS", "matches": hits, "count": hits.len() }))
            }

            "hardware_telemetry" => {
                let orch_clone = Arc::clone(orch);
                let ((cpu_percent, _cores, ram_used_bytes, ram_total_bytes), gpu, limits) =
                    tokio::task::spawn_blocking(move || {
                        let sys = SystemMonitor::cpu_and_memory();
                        let gpu = orch_clone.gpu.snapshot();
                        let limits = orch_clone.refresh_governor_telemetry();
                        (sys, gpu, limits)
                    })
                    .await
                    .map_err(|e| e.to_string())?;
                let ollama_active = orch.ollama.is_healthy().await;
                Ok(json!({
                    "status": "SUCCESS",
                    "cpu_percent": cpu_percent,
                    "ram_used_bytes": ram_used_bytes,
                    "ram_total_bytes": ram_total_bytes,
                    "gpu_percent": gpu.gpu_util_percent,
                    "vram_used_bytes": gpu.vram_used_mb * 1024 * 1024,
                    "vram_total_bytes": gpu.vram_total_mb * 1024 * 1024,
                    "ollama_active": ollama_active,
                    "model_name": orch.active_model(),
                    "configured_mode": limits.configured_mode,
                    "effective_mode": limits.effective_mode,
                    "pressure_state": limits.pressure_state,
                    "telemetry_interval_ms": limits.telemetry_interval_ms,
                    "background_polling_interval_ms": limits.background_polling_interval_ms,
                }))
            }

            "runtime.get_status" | "runtime.get_policy" => {
                let orch_clone = Arc::clone(orch);
                let limits =
                    tokio::task::spawn_blocking(move || orch_clone.refresh_governor_telemetry())
                        .await
                        .map_err(|e| e.to_string())?;
                Ok(json!({
                    "status": "SUCCESS",
                    "policy": orch.governor.policy(),
                    "limits": limits,
                    "models": orch.model_manager.snapshot(),
                    "embed_cache": orch.ollama.embed_cache_stats(),
                }))
            }

            "runtime.set_mode" => {
                let raw_mode = str_field(payload, "mode").ok_or_else(|| {
                    "mode is required (auto, balanced, performance, battery_saver).".to_string()
                })?;
                let parsed = son_config::RuntimeMode::from_str_lossy(raw_mode)
                    .ok_or_else(|| format!("Unsupported runtime mode '{raw_mode}'."))?;
                let limits = orch.governor.set_mode(parsed);
                orch.automation.set_governor(Arc::clone(&orch.governor));
                Ok(json!({
                    "status": "SUCCESS",
                    "limits": limits,
                    "policy": orch.governor.policy(),
                }))
            }

            "vision_probe" => {
                let live = payload
                    .get("live")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let report = orch
                    .vision
                    .check_capability(live)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(json!({
                    "status": "SUCCESS",
                    "report": report,
                }))
            }

            "capture_environment" => {
                let report = son_windows::ScreenInputController::check_capture_environment();
                Ok(json!({
                    "status": "SUCCESS",
                    "environment": report,
                }))
            }

            "vision_analyze" => {
                let prompt = str_field(payload, "prompt")
                    .unwrap_or("Describe what is visible on this screen.");
                let mode = str_field(payload, "mode").unwrap_or("general");
                let ocr_only = payload
                    .get("ocr_only")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                    || mode.eq_ignore_ascii_case("ocr");
                let image_path = str_field(payload, "image_path")
                    .map(str::trim)
                    .filter(|p| !p.is_empty());

                // Fast local path: Windows.Media.Ocr avoids invoking the vision LLM when only OCR is requested.
                if ocr_only {
                    let ocr_text =
                        if let Some(p) = image_path.filter(|p| std::path::Path::new(p).is_file()) {
                            orch.vision.ocr_image_file(p).map_err(|e| e.to_string())?
                        } else {
                            orch.vision.ocr_screen().map_err(|e| e.to_string())?
                        };
                    return Ok(json!({
                        "status": "SUCCESS",
                        "analysis": ocr_text,
                        "mode": "ocr",
                        "model": "Windows.Media.Ocr",
                    }));
                }

                let res = if let Some(p) = image_path.filter(|p| std::path::Path::new(p).is_file())
                {
                    orch.vision
                        .analyze_image_file(p, prompt)
                        .await
                        .map_err(|e| e.to_string())?
                } else {
                    orch.vision
                        .analyze_screen(prompt)
                        .await
                        .map_err(|e| e.to_string())?
                };
                Ok(json!({
                    "status": "SUCCESS",
                    "analysis": res.analysis,
                    "width": res.width,
                    "height": res.height,
                    "model": res.model,
                    "mode": mode,
                }))
            }

            "mcp_status" => Ok(json!({
                "status": "SUCCESS",
                "servers": orch.mcp.list_statuses(),
            })),

            "automation_list" => Ok(json!({
                "status": "SUCCESS",
                "automations": orch.desktop_automations.list(),
            })),

            "automation_create" => {
                let name = str_field(payload, "name")
                    .unwrap_or("New Automation")
                    .to_string();
                let desc = str_field(payload, "description")
                    .unwrap_or("User workflow")
                    .to_string();
                let trigger = str_field(payload, "trigger")
                    .unwrap_or("Manual / On-Demand")
                    .to_string();
                let cmd = str_field(payload, "command")
                    .unwrap_or_default()
                    .to_string();
                let steps = payload
                    .get("steps")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                            .collect()
                    })
                    .unwrap_or_else(|| vec![format!("Execute `{cmd}` via SON Backend")]);
                let item = orch
                    .desktop_automations
                    .create(name, desc, trigger, cmd, steps)
                    .map_err(|e| e.to_string())?;
                Ok(json!({ "status": "SUCCESS", "automation": item }))
            }

            "automation_toggle" => {
                let id = str_field(payload, "id").ok_or_else(|| "id required".to_string())?;
                let updated = orch
                    .desktop_automations
                    .toggle(id)
                    .map_err(|e| e.to_string())?;
                Ok(json!({ "status": "SUCCESS", "automation": updated }))
            }

            "automation_delete" => {
                let id = str_field(payload, "id").ok_or_else(|| "id required".to_string())?;
                let deleted = orch
                    .desktop_automations
                    .delete(id)
                    .map_err(|e| e.to_string())?;
                Ok(json!({ "status": "SUCCESS", "deleted": deleted }))
            }

            "automation_run" => {
                let id = str_field(payload, "id").ok_or_else(|| "id required".to_string())?;
                let items = orch.desktop_automations.list();
                let target = items
                    .into_iter()
                    .find(|i| i.id == id)
                    .ok_or_else(|| format!("Automation '{id}' not found"))?;
                let output =
                    run_safe_desktop_command(&target.command, Some(&orch.config.paths.root_dir))
                        .await?;
                let _ = orch.desktop_automations.mark_run(id, "Success");
                Ok(json!({
                    "status": "SUCCESS",
                    "output": output,
                    "timestamp": Local::now().format("%H:%M:%S").to_string(),
                }))
            }

            "task_execute" => {
                let cmd = str_field(payload, "command")
                    .ok_or_else(|| "command is required".to_string())?;
                let output =
                    run_safe_desktop_command(cmd, Some(&orch.config.paths.root_dir)).await?;
                Ok(json!({ "status": "SUCCESS", "output": output }))
            }

            "code_exec" => {
                let lang = str_field(payload, "language")
                    .unwrap_or("python")
                    .to_string();
                let code = str_field(payload, "code")
                    .ok_or_else(|| "code is required".to_string())?
                    .to_string();
                let res = orch
                    .e2b
                    .execute(SandboxExecutionRequest {
                        language: lang.clone(),
                        code,
                        timeout_seconds: 30,
                        session_id: "wpf_code_runner".to_string(),
                    })
                    .await;
                if !res.success {
                    let reason = res.error_message.clone().unwrap_or_default();
                    let action_name = format!("code_exec:{lang}");
                    let mut details = BTreeMap::new();
                    details.insert("reason".to_string(), json!(reason));
                    orch.audit.log_event(AuditEventInput {
                        event_type: "SANDBOX_EXECUTION_BLOCKED_OR_FAILED",
                        actor: "usr_primary",
                        session_id: "wpf_code_runner",
                        request_id: Some(request_id),
                        tool_name: Some(&action_name),
                        arguments: None,
                        risk_level: Some("HIGH"),
                        approval_id: None,
                        status: "DENIED",
                        details,
                    });
                }
                Ok(json!({
                    "status": if res.success { "SUCCESS" } else { "ERROR" },
                    "stdout": res.stdout,
                    "stderr": res.stderr,
                    "error": res.error_message,
                    "exit_code": res.exit_code,
                    "duration_ms": res.duration_ms,
                }))
            }

            "whatsapp_draft" => {
                let contact = str_field(payload, "contact")
                    .ok_or_else(|| "contact is required".to_string())?;
                let msg = str_field(payload, "message")
                    .ok_or_else(|| "message is required".to_string())?;
                let draft = orch
                    .whatsapp
                    .create_draft(contact, msg, 60)
                    .map_err(|e| e.to_string())?;
                Ok(json!({ "status": "SUCCESS", "draft": draft }))
            }

            "whatsapp_confirm" => {
                let draft_id = str_field(payload, "draft_id")
                    .ok_or_else(|| "draft_id is required".to_string())?;
                let draft = orch
                    .whatsapp
                    .confirm_and_open(draft_id)
                    .map_err(|e| e.to_string())?;
                Ok(json!({ "status": "SUCCESS", "draft": draft }))
            }

            "model_list" => {
                let models = orch.ollama.list_models().await.unwrap_or_default();
                Ok(json!({
                    "status": "SUCCESS",
                    "active_model": orch.active_model(),
                    "models": models,
                    "role_defaults": {
                        "main": orch.config.models.main_model,
                        "coding": orch.config.models.coding_model,
                        "planner": orch.config.models.planner_model,
                        "vision": orch.config.models.vision_model,
                        "embed": orch.config.models.embed_model,
                    }
                }))
            }

            "model_set" => {
                let model = str_field(payload, "model")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "model is required".to_string())?;
                if let Ok(installed) = orch.ollama.list_models().await {
                    if !installed
                        .iter()
                        .any(|m| son_models::model_tag_matches(m, model))
                    {
                        return Err(format!(
                            "Model '{}' is not installed in Ollama (installed: {}).",
                            model,
                            if installed.is_empty() {
                                "none".to_string()
                            } else {
                                installed.join(", ")
                            }
                        ));
                    }
                }
                orch.set_active_model(model);
                Ok(json!({
                    "status": "SUCCESS",
                    "active_model": orch.active_model(),
                }))
            }

            "voice_devices" => Ok(json!({
                "status": "SUCCESS",
                "devices": orch.voice.devices(),
                "winrt_voices": son_voice::list_winrt_voices()
                    .into_iter()
                    .map(|v| json!({ "id": v.id, "name": v.display_name, "language": v.language }))
                    .collect::<Vec<_>>(),
                "state": orch.voice.state(),
                "piper_available": orch.voice.tts.piper_exe.is_some() && orch.voice.tts.piper_model.is_some(),
            })),

            "voice_listen" => {
                let max_secs = payload
                    .get("max_secs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(8);
                let language = str_field(payload, "language").map(ToOwned::to_owned);
                let input_device = str_field(payload, "input_device").map(ToOwned::to_owned);
                let output_device = str_field(payload, "output_device").map(ToOwned::to_owned);
                let agent_mode = str_field(payload, "agent_mode")
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| "task".to_string());

                let lang_for_stt = language.clone();
                let dev_for_stt = input_device.clone();
                let orch_clone = Arc::clone(orch);
                let stt = tokio::task::spawn_blocking(move || {
                    orch_clone.voice.capture_and_transcribe_with_options(
                        max_secs,
                        lang_for_stt.as_deref(),
                        dev_for_stt.as_deref(),
                    )
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;

                let mut chat_response = None;
                let mut spoken_outcome = None;
                let auto_chat = payload
                    .get("auto_chat")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if auto_chat && !stt.text.trim().is_empty() {
                    let mut req = InterfaceRequest::new("usr_primary", "voice", stt.text.clone())
                        .map_err(|e| e.to_string())?;
                    req.metadata.insert("agent_mode".to_string(), json!(agent_mode));
                    if let Some(ref lang) = language {
                        req.metadata.insert("language".to_string(), json!(lang));
                    }
                    let resp = self.host_agent.handle_request(req).await;
                    let text_out = resp.response_text.clone();
                    chat_response = Some(resp);
                    if payload
                        .get("speak_response")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true)
                        && !text_out.trim().is_empty()
                    {
                        let orch_tts = Arc::clone(orch);
                        let lang_tts = language.clone();
                        let out_dev = output_device.clone();
                        if let Ok(Ok(outcome)) = tokio::task::spawn_blocking(move || {
                            orch_tts.voice.speak_conversational(
                                &text_out,
                                lang_tts.as_deref(),
                                out_dev.as_deref(),
                            )
                        })
                        .await
                        {
                            spoken_outcome = Some(outcome);
                        }
                    }
                }
                Ok(json!({
                    "status": "SUCCESS",
                    "transcript": stt.text,
                    "engine": stt.engine,
                    "stt_ms": stt.duration_ms,
                    "chat": chat_response,
                    "spoken": spoken_outcome,
                }))
            }

            "voice_speak" => {
                let text = str_field(payload, "text")
                    .ok_or_else(|| "text is required".to_string())?
                    .to_string();
                let language = str_field(payload, "language").map(ToOwned::to_owned);
                let output_device = str_field(payload, "output_device").map(ToOwned::to_owned);
                let orch_tts = Arc::clone(orch);
                let outcome = tokio::task::spawn_blocking(move || {
                    orch_tts.voice.speak_conversational(
                        &text,
                        language.as_deref(),
                        output_device.as_deref(),
                    )
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
                Ok(json!({
                    "status": "SUCCESS",
                    "backend": outcome.backend,
                    "interrupted": outcome.interrupted,
                    "spoken_text": outcome.spoken_text,
                    "fallback_warning": outcome.fallback_warning,
                }))
            }

            "voice_stop" => {
                orch.voice.request_stop_all();
                Ok(json!({ "status": "SUCCESS", "stopped": true }))
            }

            "camera_status" => {
                let st = orch.vision.privacy.tick_standby_check();
                let devices = son_vision::CameraManager::list_cameras();
                Ok(json!({
                    "status": "SUCCESS",
                    "camera_enabled": st.camera_enabled,
                    "privacy_mode": format!("{:?}", st.mode),
                    "devices": devices,
                    "device_count": devices.len(),
                }))
            }

            "camera_enable" => {
                orch.vision.camera.enable_camera();
                let st = orch.vision.privacy.tick_standby_check();
                orch.audit.log_event(AuditEventInput {
                    event_type: "CAMERA_PRIVACY_CHANGED",
                    actor: "usr_primary",
                    session_id: "",
                    request_id: Some(request_id),
                    tool_name: Some("camera_enable"),
                    arguments: None,
                    risk_level: Some("MEDIUM"),
                    approval_id: None,
                    status: "ALLOWED",
                    details: BTreeMap::new(),
                });
                Ok(json!({
                    "status": "SUCCESS",
                    "camera_enabled": st.camera_enabled,
                    "privacy_mode": format!("{:?}", st.mode),
                }))
            }

            "camera_disable" => {
                orch.vision.camera.disable_camera();
                let st = orch.vision.privacy.tick_standby_check();
                orch.audit.log_event(AuditEventInput {
                    event_type: "CAMERA_PRIVACY_CHANGED",
                    actor: "usr_primary",
                    session_id: "",
                    request_id: Some(request_id),
                    tool_name: Some("camera_disable"),
                    arguments: None,
                    risk_level: Some("LOW"),
                    approval_id: None,
                    status: "ALLOWED",
                    details: BTreeMap::new(),
                });
                Ok(json!({
                    "status": "SUCCESS",
                    "camera_enabled": st.camera_enabled,
                    "privacy_mode": format!("{:?}", st.mode),
                }))
            }

            "camera_capture" => {
                let idx = payload
                    .get("device_index")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize;
                let frame = orch
                    .vision
                    .camera
                    .capture_single_frame_and_release(idx)
                    .map_err(|e| e.to_string())?;
                Ok(json!({
                    "status": "SUCCESS",
                    "device_name": frame.device_name,
                    "byte_count": frame.jpeg_bytes.len(),
                    "privacy_mode": format!("{:?}", frame.privacy_mode),
                }))
            }

            "stt_capabilities" => Ok(json!({
                "status": "SUCCESS",
                "capabilities": orch.voice.stt.capability_report(),
                "sapi_voices": son_voice::LocalTtsEngine::list_sapi_voices(),
            })),

            "system.health" => {
                let force = payload
                    .get("force")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let health_snapshot = orch.health_probes_cached_or_refresh(force).await;
                let limits = orch.governor.evaluate_current();
                let sample = orch.governor.latest_sample();
                let breakers = orch.circuit_breakers.snapshots();
                let tasks = orch.supervision.tasks_snapshot();
                let stages = orch.supervision.startup_stages();
                let shutdown_steps = orch.supervision.shutdown_steps();
                let mm = orch.model_manager.snapshot();
                let active_workflows = orch
                    .workflow
                    .store
                    .list_workflows(Some(son_workflow::WorkflowState::Running), 200)
                    .map(|list| list.len())
                    .unwrap_or(0);
                Ok(json!({
                    "status": "SUCCESS",
                    "overall_status": health_snapshot.status,
                    "health_snapshot": health_snapshot,
                    "limits": limits,
                    "resource_sample": sample,
                    "circuit_breakers": breakers,
                    "supervised_tasks": tasks,
                    "startup_stages": stages,
                    "shutdown_steps": shutdown_steps,
                    "model_resources": mm,
                    "active_workflows": active_workflows,
                    "active_browser_sessions": orch.browser.active_session_count(),
                    "ipc_connections": crate::active_ipc_connections(),
                }))
            }

            "system.diagnostics" => {
                let limit = payload.get("limit").and_then(|v| v.as_u64()).unwrap_or(100) as usize;
                let comp = str_field(payload, "component");
                let cat = str_field(payload, "category").and_then(|c| match c {
                    "operation" => Some(DiagnosticCategory::Operation),
                    "error" => Some(DiagnosticCategory::Error),
                    "slow_operation" => Some(DiagnosticCategory::SlowOperation),
                    "recovery" => Some(DiagnosticCategory::Recovery),
                    "health_transition" => Some(DiagnosticCategory::HealthTransition),
                    "resource_pressure" => Some(DiagnosticCategory::ResourcePressure),
                    "circuit_breaker" => Some(DiagnosticCategory::CircuitBreaker),
                    "lifecycle" => Some(DiagnosticCategory::Lifecycle),
                    _ => None,
                });
                let snap = orch.diagnostics.snapshot(limit, cat, comp);
                Ok(json!({
                    "status": "SUCCESS",
                    "diagnostics": snap,
                    "circuit_breakers": orch.circuit_breakers.snapshots(),
                }))
            }

            "system.diagnostics.clear" => {
                orch.diagnostics.clear_records();
                orch.audit.log_event(AuditEventInput {
                    event_type: "DIAGNOSTICS_BUFFER_CLEARED",
                    actor: "usr_primary",
                    session_id: "",
                    request_id: Some(request_id),
                    tool_name: Some("system.diagnostics.clear"),
                    arguments: None,
                    risk_level: Some("LOW"),
                    approval_id: None,
                    status: "ALLOWED",
                    details: BTreeMap::new(),
                });
                Ok(json!({ "status": "SUCCESS", "cleared": true }))
            }

            "system.recovery_action" => {
                let comp = str_field(payload, "component")
                    .ok_or_else(|| "component is required".to_string())?;
                let confirmed = payload
                    .get("confirmed")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                // Disruptive recovery actions (DB backup restore, browser/MCP reset) require explicit confirmation.
                if matches!(
                    comp.trim().to_ascii_lowercase().as_str(),
                    "sqlite_backup" | "browser" | "browser_sessions" | "mcp"
                ) && !confirmed
                {
                    return Err(format!(
                        "Explicit user confirmation ('confirmed: true') is required before recovering '{comp}'."
                    ));
                }
                let res = orch.recover_subsystem(comp, Some(request_id)).await?;
                Ok(json!({ "status": "SUCCESS", "result": res }))
            }

            "diagnostics.preview_bundle" => {
                let preview = preview_support_bundle(orch).await;
                Ok(json!({ "status": "SUCCESS", "preview": preview }))
            }

            "diagnostics.export_bundle" => {
                let confirmed = payload
                    .get("confirmed")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if !confirmed {
                    return Err(
                        "Support bundle export requires user inspection and confirmation ('confirmed: true').".to_string()
                    );
                }
                let path = str_field(payload, "path")
                    .ok_or_else(|| "Target .zip path is required".to_string())?;
                export_support_bundle(orch, path, Some(request_id)).await
            }

            // Domain sub-dispatchers grouped by action prefix.
            a if a.starts_with("workflow.") => {
                dispatch_workflow_action(orch, a, payload, request_id).await
            }

            a if a.starts_with("browser.") || a.starts_with("computer.") => {
                dispatch_computer_use_action(orch, a, payload, request_id).await
            }

            a if a.starts_with("routine.") || a.starts_with("automation.") => {
                dispatch_automation_action(orch, a, payload, request_id).await
            }

            a if a.starts_with("python.") => {
                dispatch_python_action(orch, a, payload, request_id).await
            }

            a if a.starts_with("live.") => {
                dispatch_live_action(orch, a, payload, request_id).await
            }

            "runtime.lifecycle_status" => Ok(json!({
                "status": "SUCCESS",
                "lifecycle": orch.runtime_lifecycle_snapshot(),
            })),

            "runtime.set_posture" => {
                let raw = str_field(payload, "posture")
                    .ok_or_else(|| "posture is required".to_string())?;
                let posture = son_runtime::UiLifecyclePosture::parse(raw)
                    .ok_or_else(|| format!("Unknown UI posture '{raw}'"))?;
                orch.set_ui_posture(posture);
                Ok(json!({
                    "status": "SUCCESS",
                    "ui_posture": posture.as_str(),
                    "lifecycle": orch.runtime_lifecycle_snapshot(),
                }))
            }

            "runtime.recover_stale" => {
                let now_epoch = epoch_secs();
                let recovered = orch
                    .lease_store
                    .recover_stale_heartbeats(&orch.boot_id, 60.0, now_epoch)?;
                let wf_reclaimed = orch
                    .active_workflow()
                    .store()
                    .reclaim_stale_workflow_leases(&orch.boot_id, now_epoch)
                    .map_err(|e| e.to_string())?;
                Ok(json!({
                    "status": "SUCCESS",
                    "recovered_heartbeats": recovered,
                    "reclaimed_workflow_leases": wf_reclaimed,
                }))
            }

            a if a.starts_with("profile.")
                || a.starts_with("onboarding.")
                || a.starts_with("privacy.")
                || a.starts_with("provider.")
                || a.starts_with("usage.")
                || a.starts_with("connector.")
                || a.starts_with("skill.")
                || a.starts_with("memory.")
                || a.starts_with("conversation.")
                || a.starts_with("project.")
                || a.starts_with("goal.")
                || a.starts_with("research.")
                || a.starts_with("monitoring.")
                || a.starts_with("coworker.") =>
            {
                dispatch_v5_action(orch, a, payload, request_id).await
            }

            _ => Err(format!("Unknown IPC action: '{action}'")),
        }
    }
}

/// Executes desktop automation/task commands through an explicit allowlist (`git`, `docker`, `get-process`).
async fn run_safe_desktop_command(
    command: &str,
    workspace_root: Option<&std::path::Path>,
) -> Result<String, String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err("Empty command".to_string());
    }
    let runner = ControlledShellRunner::default();
    // Route safe well-known commands natively or strictly through ControlledShellRunner allowlist
    let lower = trimmed.to_ascii_lowercase();
    if lower == "git status" || lower.starts_with("git ") {
        let parts: Vec<String> = trimmed
            .split_whitespace()
            .skip(1)
            .map(ToOwned::to_owned)
            .collect();
        let out = runner
            .run("git", &parts, workspace_root, 20)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(if out.stdout.is_empty() {
            out.stderr
        } else {
            out.stdout
        });
    }
    if lower.starts_with("docker ") {
        let parts: Vec<String> = trimmed
            .split_whitespace()
            .skip(1)
            .map(ToOwned::to_owned)
            .collect();
        let out = runner
            .run("docker", &parts, None, 25)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(if out.stdout.is_empty() {
            out.stderr
        } else {
            out.stdout
        });
    }
    if lower.contains("get-process") {
        let sys = SystemMonitor::snapshot();
        let procs = son_windows::NativeProcessManager::list_processes(8);
        return Ok(serde_json::to_string_pretty(&json!({
            "cpu_percent": sys.cpu_percent,
            "ram_used_mb": sys.ram_used_bytes / (1024 * 1024),
            "top_processes": procs,
        }))
        .unwrap_or_default());
    }
    Err(format!(
        "Security Policy blocked raw command '{trimmed}'; only approved allowlisted commands (git, docker, telemetry) execute from Desktop IPC."
    ))
}

fn str_field<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key).and_then(|v| v.as_str())
}

fn build_chat_interface_request(
    orch: &son_core::SonOrchestrator,
    payload: &Value,
    request_id: &str,
) -> Result<InterfaceRequest, String> {
    let prompt = str_field(payload, "prompt")
        .unwrap_or_default()
        .trim()
        .to_string();
    let user_id = str_field(payload, "user_id").unwrap_or("usr_primary");
    let canon_user = orch
        .identity
        .resolve_user_id(user_id)
        .unwrap_or_else(|| "usr_primary".to_string());
    let session_id = str_field(payload, "session_id").map(ToOwned::to_owned);
    let conversation_id = str_field(payload, "conversation_id")
        .unwrap_or("conv_desktop")
        .to_string();

    let mut req =
        InterfaceRequest::new(canon_user, "desktop", prompt).map_err(|e| e.to_string())?;
    req.request_id = request_id.to_string();
    req.session_id = session_id;
    req.conversation_id = Some(conversation_id);
    if let Some(app_id) = str_field(payload, "approval_id") {
        req.metadata
            .insert("approval_id".to_string(), json!(app_id));
    }
    for key in [
        "agent_mode",
        "operating_mode",
        "provider_id",
        "model",
        "cloud_confirmed",
        "has_file_attachments",
        "has_image_attachments",
        "skip_clarification",
        "clarification_answer",
        "max_tool_turns",
        "wall_clock_deadline_secs",
        "token_budget",
        "monetary_budget_usd",
        "max_tool_calls",
    ] {
        if let Some(val) = payload.get(key) {
            req.metadata.insert(key.to_string(), val.clone());
        }
    }
    Ok(req)
}

fn epoch_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
