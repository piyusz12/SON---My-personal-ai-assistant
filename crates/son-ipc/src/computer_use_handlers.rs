//! IPC sub-dispatcher for `browser.*` and `computer.*` computer-use inspection actions.
//!
//! Role in SON: Invoked by `ProtocolDispatcher::route_action` to manage CDP browser sessions
//! (`orch.browser`), window enumeration, UIA inspection, and window screenshots (`orch.computer_use`).
//! Invariants:
//! - Enforces `CURRENT_IPC_SCHEMA_VERSION` (`"1.0"`), bounded allowlists (`MAX_ALLOWLIST_ITEMS`),
//!   and bounded ID/query string lengths.
//! - Redacts potential secrets from scraped page text, titles, and UIA element names via
//!   `redact_secrets_str` before returning them over IPC.
//! - Audits session creation, closure, and window captures.

use serde_json::{json, Value};
use son_browser::{sanitize_url_for_audit, BrowserKind, BrowserNetworkPolicy, LaunchSessionOptions};
use son_core::SonOrchestrator;
use son_security::audit::{redact_secrets_str, AuditEventInput};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

const CURRENT_IPC_SCHEMA_VERSION: &str = "1.0";
const MAX_ID_LEN: usize = 128;
const MAX_QUERY_LEN: usize = 256;
const MAX_URL_LEN: usize = 2048;
const MAX_ALLOWLIST_ITEMS: usize = 32;

/// Dispatches `browser.*` and `computer.*` IPC envelopes against `orch.browser` and `orch.computer_use`.
pub async fn dispatch_computer_use_action(
    orch: &Arc<SonOrchestrator>,
    action: &str,
    payload: &Value,
    request_id: &str,
) -> Result<Value, String> {
    // Reject incompatible schema versions before mutating browser or desktop state.
    if let Some(ver) = payload.get("schema_version").and_then(|v| v.as_str()) {
        if ver != CURRENT_IPC_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported computer-use IPC schema_version '{ver}' (expected '{CURRENT_IPC_SCHEMA_VERSION}')."
            ));
        }
    }

    let actor = resolve_authorized_actor(orch, payload)?;
    let correlation_id = format!("corr_{request_id}");

    match action {
        "browser.create_session" => {
            let headless = payload
                .get("headless")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let persistent_profile_name = str_field(payload, "persistent_profile_name")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    if s.len() > MAX_ID_LEN {
                        Err(format!(
                            "persistent_profile_name exceeds max length ({MAX_ID_LEN})."
                        ))
                    } else {
                        Ok(s.to_string())
                    }
                })
                .transpose()?;
            let preferred_browser = str_field(payload, "preferred_browser")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| match s.to_ascii_lowercase().as_str() {
                    "chrome" => Ok(BrowserKind::Chrome),
                    "edge" | "msedge" => Ok(BrowserKind::Edge),
                    "brave" => Ok(BrowserKind::Brave),
                    other => Err(format!("Unsupported preferred_browser '{other}'")),
                })
                .transpose()?;

            // Build per-session origin/domain allowlists from bounded user inputs.
            let allowed_local_origins = parse_bounded_string_list(
                payload.get("allowed_local_origins"),
                "allowed_local_origins",
            )?
            .into_iter()
            .collect();
            let allowed_domains =
                parse_bounded_string_list(payload.get("allowed_domains"), "allowed_domains")?;

            let policy = BrowserNetworkPolicy {
                allowed_local_origins,
                allowed_domains,
                ..BrowserNetworkPolicy::default()
            };

            let info = orch
                .browser
                .launch_session(LaunchSessionOptions {
                    preferred_browser,
                    headless,
                    persistent_profile_name,
                    network_policy: policy,
                })
                .await
                .map_err(|e| e.to_string())?;

            let mut details = BTreeMap::new();
            details.insert("correlation_id".to_string(), json!(correlation_id));
            details.insert("browser_session_id".to_string(), json!(info.session_id));
            details.insert(
                "browser_kind".to_string(),
                json!(info.browser_kind.as_str()),
            );
            details.insert("headless".to_string(), json!(headless));
            orch.audit.log_event(AuditEventInput {
                event_type: "BROWSER_SESSION_CREATED",
                actor: &actor,
                session_id: "",
                request_id: Some(request_id),
                tool_name: Some("browser.create_session"),
                arguments: None,
                risk_level: Some("MEDIUM"),
                approval_id: None,
                status: "SUCCESS",
                details,
            });

            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "session": info,
            }))
        }

        "browser.close_session" => {
            let session_id = required_id(payload, "session_id")?;
            let clear_profile_data = payload
                .get("clear_profile_data")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            orch.browser
                .close_session(session_id, clear_profile_data)
                .map_err(|e| e.to_string())?;

            let mut details = BTreeMap::new();
            details.insert("correlation_id".to_string(), json!(correlation_id));
            details.insert("browser_session_id".to_string(), json!(session_id));
            orch.audit.log_event(AuditEventInput {
                event_type: "BROWSER_SESSION_CLOSED",
                actor: &actor,
                session_id: "",
                request_id: Some(request_id),
                tool_name: Some("browser.close_session"),
                arguments: None,
                risk_level: Some("LOW"),
                approval_id: None,
                status: "SUCCESS",
                details,
            });

            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "session_id": session_id,
                "closed": true,
            }))
        }

        "browser.list_sessions" => {
            let sessions = orch.browser.list_sessions();
            let installed = orch.browser.installed_browsers();
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "count": sessions.len(),
                "sessions": sessions,
                "installed_browsers": installed,
            }))
        }

        "browser.list_tabs" => {
            let session_id = required_id(payload, "session_id")?;
            let tabs = orch
                .browser
                .list_tabs(session_id)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "session_id": session_id,
                "count": tabs.len(),
                "tabs": tabs,
            }))
        }

        "browser.navigate" => {
            if orch.live.is_kill_switch_engaged() {
                return Err(
                    "Kill switch is engaged; browser navigation blocked until a new session starts."
                        .to_string(),
                );
            }
            let session_id = required_id(payload, "session_id")?;
            let tab_id = str_field(payload, "tab_id")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(tid) = tab_id {
                if tid.len() > MAX_ID_LEN {
                    return Err(format!("tab_id exceeds max length ({MAX_ID_LEN})."));
                }
            }
            let raw_url = str_field(payload, "url")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "url is required for browser.navigate".to_string())?;
            if raw_url.len() > MAX_URL_LEN {
                return Err(format!("url exceeds max length ({MAX_URL_LEN})."));
            }
            let timeout_secs = payload
                .get("timeout_secs")
                .and_then(|v| v.as_f64())
                .unwrap_or(15.0)
                .clamp(3.0, 60.0);

            let safe_requested = sanitize_url_for_audit(raw_url);
            let cancel = orch.live.session_cancel_token();
            let t_nav = Instant::now();
            let nav_res = tokio::select! {
                _ = cancel.cancelled() => {
                    Err("Browser navigation cancelled by Kill Switch / stop request.".to_string())
                }
                r = tokio::time::timeout(
                    Duration::from_secs_f64(timeout_secs + 2.0),
                    orch.browser.navigate(session_id, tab_id, raw_url, timeout_secs),
                ) => match r {
                    Ok(Ok(obs)) => Ok(obs),
                    Ok(Err(e)) => Err(e.to_string()),
                    Err(_) => Err(format!("Browser navigation timed out after {timeout_secs:.0} s.")),
                }
            };
            let nav_ms = (t_nav.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0;

            match nav_res {
                Ok(mut obs) => {
                    obs.visible_text_wrapped = redact_secrets_str(&obs.visible_text_wrapped);
                    obs.title = redact_secrets_str(&obs.title);
                    let safe_final = sanitize_url_for_audit(&obs.url);
                    let mut details = BTreeMap::new();
                    details.insert("correlation_id".to_string(), json!(correlation_id));
                    details.insert("browser_session_id".to_string(), json!(session_id));
                    details.insert("requested_url".to_string(), json!(safe_requested));
                    details.insert("final_url".to_string(), json!(safe_final));
                    details.insert("nav_ms".to_string(), json!(nav_ms));
                    details.insert(
                        "prompt_injection_detected".to_string(),
                        json!(obs.prompt_injection_detected),
                    );
                    orch.audit.log_event(AuditEventInput {
                        event_type: "BROWSER_NAVIGATED",
                        actor: &actor,
                        session_id: "",
                        request_id: Some(request_id),
                        tool_name: Some("browser.navigate"),
                        arguments: None,
                        risk_level: Some("MEDIUM"),
                        approval_id: None,
                        status: "SUCCESS",
                        details,
                    });

                    Ok(json!({
                        "status": "SUCCESS",
                        "correlation_id": correlation_id,
                        "session_id": session_id,
                        "tab_id": obs.tab_id,
                        "requested_url": raw_url,
                        "final_url": obs.url,
                        "title": obs.title,
                        "nav_ms": nav_ms,
                        "prompt_injection_detected": obs.prompt_injection_detected,
                        "injection_rules": obs.injection_rules,
                        "observation": obs,
                    }))
                }
                Err(err) => {
                    let mut details = BTreeMap::new();
                    details.insert("correlation_id".to_string(), json!(correlation_id));
                    details.insert("browser_session_id".to_string(), json!(session_id));
                    details.insert("requested_url".to_string(), json!(safe_requested));
                    details.insert("error".to_string(), json!(redact_secrets_str(&err)));
                    details.insert("nav_ms".to_string(), json!(nav_ms));
                    orch.audit.log_event(AuditEventInput {
                        event_type: "BROWSER_NAVIGATE_BLOCKED_OR_FAILED",
                        actor: &actor,
                        session_id: "",
                        request_id: Some(request_id),
                        tool_name: Some("browser.navigate"),
                        arguments: None,
                        risk_level: Some("MEDIUM"),
                        approval_id: None,
                        status: "ERROR",
                        details,
                    });
                    Err(err)
                }
            }
        }

        "browser.inspect_tab" => {
            let session_id = required_id(payload, "session_id")?;
            let tab_id = str_field(payload, "tab_id")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(tid) = tab_id {
                if tid.len() > MAX_ID_LEN {
                    return Err(format!("tab_id exceeds max length ({MAX_ID_LEN})."));
                }
            }
            let max_chars = payload
                .get("max_text_chars")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).clamp(200, 16_000))
                .or(Some(4_000));

            // Scrub sensitive tokens/secrets from browser DOM text and title before IPC serialization.
            let mut obs = orch
                .browser
                .inspect_page(session_id, tab_id, max_chars)
                .await
                .map_err(|e| e.to_string())?;
            obs.visible_text_wrapped = redact_secrets_str(&obs.visible_text_wrapped);
            obs.title = redact_secrets_str(&obs.title);

            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "session_id": session_id,
                "observation": obs,
            }))
        }

        "browser.get_status" => {
            let sessions = orch.browser.list_sessions();
            let installed_browsers = orch.browser.installed_browsers();
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "active_count": sessions.len(),
                "installed_browsers": installed_browsers,
                "sessions": sessions,
            }))
        }

        "computer.list_windows" => {
            let query = bounded_optional_query(payload, "query")?.unwrap_or_default();
            let mut windows = orch.computer_use.list_windows(&query);
            windows.truncate(50);
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "count": windows.len(),
                "windows": windows,
            }))
        }

        "computer.inspect_window" => {
            let window_query = required_query(payload, "window_query")?;
            let max_elements = payload
                .get("max_elements")
                .and_then(|v| v.as_u64())
                .unwrap_or(25)
                .clamp(1, 60) as usize;

            // Redact potential secrets from native UI Automation element names (e.g., password fields/titles).
            let mut report = orch
                .computer_use
                .inspect_window(window_query, max_elements)
                .map_err(|e| e.to_string())?;
            for elem in &mut report.ui_elements {
                elem.name = redact_secrets_str(&elem.name);
            }

            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "inspection": report,
            }))
        }

        "computer.capture" => {
            let window_query = required_query(payload, "window_query")?;
            let captures_dir = orch.config.paths.data_dir.join("captures");
            std::fs::create_dir_all(&captures_dir)
                .map_err(|e| format!("Failed creating captures directory: {e}"))?;
            let out_path = captures_dir.join(format!("ipc_{}.jpg", Uuid::new_v4().simple()));

            let (window, saved_path, bytes) = orch
                .computer_use
                .capture_window_to_file(window_query, &out_path)
                .map_err(|e| e.to_string())?;

            let mut details = BTreeMap::new();
            details.insert("correlation_id".to_string(), json!(correlation_id));
            details.insert("window_title".to_string(), json!(window.title));
            details.insert("bytes".to_string(), json!(bytes));
            orch.audit.log_event(AuditEventInput {
                event_type: "COMPUTER_WINDOW_CAPTURED",
                actor: &actor,
                session_id: "",
                request_id: Some(request_id),
                tool_name: Some("computer.capture"),
                arguments: None,
                risk_level: Some("LOW"),
                approval_id: None,
                status: "SUCCESS",
                details,
            });

            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "window": window,
                "image_path": saved_path.to_string_lossy().to_string(),
                "byte_count": bytes,
            }))
        }

        "computer.get_capabilities" => {
            let browsers = orch.browser.installed_browsers();
            let applications = orch.computer_use.probe_installed_applications();
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "browsers": browsers,
                "applications": applications,
                "adapters": ["BrowserCdp", "WindowsUia", "WindowsInputOcr"],
            }))
        }

        "computer.get_status" => {
            let browser_sessions = orch.browser.list_sessions();
            let installed_browsers = orch.browser.installed_browsers();
            let applications = orch.computer_use.probe_installed_applications();
            let mut windows = orch.computer_use.list_windows("");
            windows.truncate(30);
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "browser_sessions": browser_sessions,
                "installed_browsers": installed_browsers,
                "applications": applications,
                "windows": windows,
            }))
        }

        other if matches!(
            other,
            "computer.activate_window"
                | "computer.read_text"
                | "computer.request_action_approval"
                | "computer.click_element"
                | "computer.enter_text"
                | "computer.detect_dialogs"
                | "computer.multi_app_status"
                | "computer.recover_multi_app"
                | "computer.cancel_multi_app"
                | "computer.plan_multi_app"
                | "computer.resolve_multi_app_approval"
        ) => {
            crate::multi_app_handlers::dispatch_multi_app_action(
                orch,
                other,
                payload,
                request_id,
                &actor,
                &correlation_id,
            )
            .await
        }

        _ => Err(format!("Unknown computer-use IPC action: '{action}'")),
    }
}

fn str_field<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key).and_then(|v| v.as_str())
}

fn required_id<'a>(val: &'a Value, key: &str) -> Result<&'a str, String> {
    let raw = str_field(val, key)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} is required"))?;
    if raw.len() > MAX_ID_LEN {
        return Err(format!("{key} exceeds max length ({MAX_ID_LEN})."));
    }
    Ok(raw)
}

fn required_query<'a>(val: &'a Value, key: &str) -> Result<&'a str, String> {
    let raw = str_field(val, key)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} is required"))?;
    if raw.len() > MAX_QUERY_LEN {
        return Err(format!("{key} exceeds max length ({MAX_QUERY_LEN})."));
    }
    Ok(raw)
}

fn bounded_optional_query(val: &Value, key: &str) -> Result<Option<String>, String> {
    let Some(raw) = str_field(val, key).map(str::trim) else {
        return Ok(None);
    };
    if raw.len() > MAX_QUERY_LEN {
        return Err(format!("{key} exceeds max length ({MAX_QUERY_LEN})."));
    }
    Ok(Some(raw.to_string()))
}

/// Parses an optional JSON array of non-empty strings bounded by `MAX_ALLOWLIST_ITEMS` and `MAX_QUERY_LEN`.
fn parse_bounded_string_list(val: Option<&Value>, key: &str) -> Result<Vec<String>, String> {
    let Some(Value::Array(items)) = val else {
        return Ok(Vec::new());
    };
    if items.len() > MAX_ALLOWLIST_ITEMS {
        return Err(format!(
            "{key} exceeds max allowed items ({MAX_ALLOWLIST_ITEMS})."
        ));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(format!("{key} must contain non-empty strings."));
        };
        if s.len() > MAX_QUERY_LEN {
            return Err(format!("{key} entry exceeds max length ({MAX_QUERY_LEN})."));
        }
        out.push(s.to_string());
    }
    Ok(out)
}

/// Resolves the canonical caller identity and checks policy authorization for computer-use actions.
fn resolve_authorized_actor(orch: &SonOrchestrator, payload: &Value) -> Result<String, String> {
    let raw = str_field(payload, "actor")
        .or_else(|| str_field(payload, "user_id"))
        .unwrap_or("usr_primary");
    let canon = orch
        .identity
        .resolve_user_id(raw)
        .unwrap_or_else(|| raw.to_string());
    if !orch.policy.is_user_authorized(&canon, "") {
        return Err(format!(
            "Unauthorized actor '{canon}' for computer-use IPC operation."
        ));
    }
    Ok(canon)
}
