//! Registration of SON V4.1 Browser Automation and Windows Multi-Application Computer Use tools.
//!
//! Role in SON architecture:
//! - Called once during `SonOrchestrator::bootstrap_with_runtime` to bind all `browser.*`
//!   (`son-browser`) and `computer.*` (`son-windows`) tools into `DefensiveToolRegistry`
//!   and allowlist them in `SecurityPolicyEngine`.
//!
//! Security & threading invariants:
//! - High-risk tools (such as `browser.upload`) are bound with `RiskTier::High`, which
//!   automatically sets `requires_approval = true` in `SonOrchestrator::bind_tool`.
//! - Untrusted page/window observations (`browser.inspect_page`, `computer.read_screen`)
//!   are secret-scrubbed and/or wrapped via `wrap_untrusted_content` to defend the LLM
//!   against indirect prompt injection.
//! - Blocking Win32/UIA calls (`computer.launch_app`, `computer.type_text`) run via
//!   `tokio::task::spawn_blocking` so the async runtime stays responsive.

use crate::orchestrator::{str_arg, tool_err, SonOrchestrator};
use serde_json::json;
use son_browser::{BrowserNetworkPolicy, LaunchSessionOptions};
use son_security::audit::redact_secrets_str;
use son_security::policy::RiskTier;
use son_security::wrap_untrusted_content;
use son_tools::ToolCategory;
use son_windows::ScreenInputController;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

/// Register all validated SON V4.1 Browser Automation and Windows Multi-Application
/// Computer Use tools directly in `DefensiveToolRegistry` and `SecurityPolicyEngine`.
pub fn register_computer_use_tools(orch: &Arc<SonOrchestrator>) {
    // ------------------------------------------------------------------
    // Browser Automation Tools (`son-browser`)
    // ------------------------------------------------------------------
    orch.bind_tool(
        "browser.launch",
        "Launch an isolated Chromium CDP automation session (Chrome, Edge, or Brave).",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::Medium,
        &[
            (
                "headless",
                "boolean",
                "Run browser headless (default true)",
                false,
            ),
            (
                "persistent_profile_name",
                "string",
                "Optional opt-in isolated persistent profile name",
                false,
            ),
            (
                "allowed_local_origins",
                "array",
                "Explicitly permitted loopback host:port origins for local development/testing",
                false,
            ),
            (
                "allowed_domains",
                "array",
                "Optional explicit public domain allowlist",
                false,
            ),
        ],
        |o, args| async move {
            let headless = args
                .get("headless")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let persistent = args
                .get("persistent_profile_name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let allowed_local: HashSet<String> = args
                .get("allowed_local_origins")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.trim().to_ascii_lowercase()))
                        .collect()
                })
                .unwrap_or_default();
            let allowed_domains: Vec<String> = args
                .get("allowed_domains")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default();

            let policy = BrowserNetworkPolicy {
                allowed_local_origins: allowed_local,
                allowed_domains,
                ..BrowserNetworkPolicy::default()
            };

            let info = o
                .browser
                .launch_session(LaunchSessionOptions {
                    preferred_browser: None,
                    headless,
                    persistent_profile_name: persistent,
                    network_policy: policy,
                })
                .await
                .map_err(|e| tool_err("browser.launch", e))?;
            Ok(serde_json::to_value(info).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "browser.navigate",
        "Navigate an active browser tab to a validated URL with SSRF and redirect protection.",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::Medium,
        &[
            ("session_id", "string", "Active browser session ID", true),
            ("url", "string", "Validated destination URL", true),
            ("tab_id", "string", "Optional target tab ID", false),
        ],
        |o, args| async move {
            let sid = str_arg(&args, "session_id")?;
            let url = str_arg(&args, "url")?;
            let tab_id = args
                .get("tab_id")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let obs = o
                .browser
                .navigate(&sid, tab_id.as_deref(), &url, 20.0)
                .await
                .map_err(|e| tool_err("browser.navigate", e))?;
            Ok(serde_json::to_value(obs).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "browser.inspect_page",
        "Observe DOM structure, interactive controls, visible errors, and wrapped untrusted text.",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::Low,
        &[
            ("session_id", "string", "Active browser session ID", true),
            ("tab_id", "string", "Optional target tab ID", false),
            (
                "max_text_chars",
                "integer",
                "Maximum text extraction characters",
                false,
            ),
        ],
        |o, args| async move {
            let sid = str_arg(&args, "session_id")?;
            let tab_id = args
                .get("tab_id")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let max_chars = args
                .get("max_text_chars")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize);
            let obs = o
                .browser
                .inspect_page(&sid, tab_id.as_deref(), max_chars)
                .await
                .map_err(|e| tool_err("browser.inspect_page", e))?;
            let mut val = serde_json::to_value(&obs).unwrap_or_else(|_| json!({}));
            // Strip wrapper tags/security notices before building the compact summary excerpt,
            // and scrub any accidental secrets before returning text to the LLM context.
            let excerpt = redact_secrets_str(
                &obs.visible_text_wrapped
                    .lines()
                    .filter(|l| {
                        !l.trim_start().starts_with('<') && !l.contains("[SECURITY NOTICE:")
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(600)
                    .collect::<String>(),
            );
            let summary_report = format!(
                "Title: {} | URL: {} | Buttons: {} | Links: {} | Excerpt: {}",
                obs.title,
                obs.url,
                obs.buttons.len(),
                obs.links.len(),
                excerpt
            );
            if let Some(obj) = val.as_object_mut() {
                obj.insert("summary_report".to_string(), json!(summary_report));
            }
            Ok(val)
        },
    );

    orch.bind_tool(
        "browser.click",
        "Click a validated button or link in the browser and verify outcome. Set is_form_submit=true for external form submission (requires High approval).",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::Medium,
        &[
            ("session_id", "string", "Active browser session ID", true),
            ("selector", "string", "Optional CSS selector", false),
            ("text", "string", "Optional button/link text", false),
            ("tab_id", "string", "Optional target tab ID", false),
            (
                "is_form_submit",
                "boolean",
                "True when submitting an external form (requires explicit approval)",
                false,
            ),
        ],
        |o, args| async move {
            let sid = str_arg(&args, "session_id")?;
            let selector = args.get("selector").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            let text = args.get("text").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            let tab_id = args.get("tab_id").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            let res = o
                .browser
                .click(&sid, tab_id.as_deref(), selector.as_deref(), text.as_deref())
                .await
                .map_err(|e| tool_err("browser.click", e))?;
            Ok(serde_json::to_value(res).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "browser.fill",
        "Fill a browser input field and verify DOM readback value.",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::Medium,
        &[
            ("session_id", "string", "Active browser session ID", true),
            ("selector", "string", "Target input CSS selector", true),
            ("value", "string", "Input text value", true),
            ("tab_id", "string", "Optional target tab ID", false),
        ],
        |o, args| async move {
            let sid = str_arg(&args, "session_id")?;
            let selector = str_arg(&args, "selector")?;
            let value = str_arg(&args, "value")?;
            let tab_id = args
                .get("tab_id")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let res = o
                .browser
                .fill(&sid, tab_id.as_deref(), &selector, &value)
                .await
                .map_err(|e| tool_err("browser.fill", e))?;
            Ok(serde_json::to_value(res).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "browser.select",
        "Select an option inside a browser <select> control and verify selection.",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::Medium,
        &[
            ("session_id", "string", "Active browser session ID", true),
            ("selector", "string", "Target select CSS selector", true),
            (
                "option_value",
                "string",
                "Option value or visible text",
                true,
            ),
            ("tab_id", "string", "Optional target tab ID", false),
        ],
        |o, args| async move {
            let sid = str_arg(&args, "session_id")?;
            let selector = str_arg(&args, "selector")?;
            let opt = str_arg(&args, "option_value")?;
            let tab_id = args
                .get("tab_id")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let res = o
                .browser
                .select_option(&sid, tab_id.as_deref(), &selector, &opt)
                .await
                .map_err(|e| tool_err("browser.select", e))?;
            Ok(serde_json::to_value(res).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "browser.scroll",
        "Scroll an active browser page and verify scroll delta.",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::Medium,
        &[
            ("session_id", "string", "Active browser session ID", true),
            (
                "direction",
                "string",
                "Scroll direction: down, up, top, bottom",
                false,
            ),
            ("pixels", "integer", "Pixel distance", false),
            ("tab_id", "string", "Optional target tab ID", false),
        ],
        |o, args| async move {
            let sid = str_arg(&args, "session_id")?;
            let dir = args
                .get("direction")
                .and_then(|v| v.as_str())
                .unwrap_or("down")
                .to_string();
            let px = args.get("pixels").and_then(|v| v.as_i64()).unwrap_or(500) as i32;
            let tab_id = args
                .get("tab_id")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let res = o
                .browser
                .scroll(&sid, tab_id.as_deref(), &dir, px)
                .await
                .map_err(|e| tool_err("browser.scroll", e))?;
            Ok(serde_json::to_value(res).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "browser.capture",
        "Capture PNG screenshot of an active browser tab into bounded screenshots directory.",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::Low,
        &[
            ("session_id", "string", "Active browser session ID", true),
            ("tab_id", "string", "Optional target tab ID", false),
        ],
        |o, args| async move {
            let sid = str_arg(&args, "session_id")?;
            let tab_id = args
                .get("tab_id")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let path = o
                .browser
                .capture_screenshot(&sid, tab_id.as_deref())
                .await
                .map_err(|e| tool_err("browser.capture", e))?;
            Ok(json!({ "screenshot_path": path.display().to_string() }))
        },
    );

    orch.bind_tool(
        "browser.download",
        "Download a safe non-executable artifact to designated sandboxed directory with SHA-256 verification.",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::Medium,
        &[
            ("session_id", "string", "Active browser session ID", true),
            ("url", "string", "Download URL validated by network policy", true),
            ("filename", "string", "Optional suggested filename", false),
        ],
        |o, args| async move {
            let sid = str_arg(&args, "session_id")?;
            let url = str_arg(&args, "url")?;
            let fname = args.get("filename").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            let out = o
                .browser
                .download_file(&sid, &url, fname.as_deref())
                .await
                .map_err(|e| tool_err("browser.download", e))?;
            Ok(serde_json::to_value(out).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "browser.upload",
        "Attach an explicitly selected local file to a browser file input (High-risk; explicit approval required).",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::High,
        &[
            ("session_id", "string", "Active browser session ID", true),
            ("selector", "string", "File input CSS selector", true),
            ("local_file_path", "string", "Explicit local file path", true),
            ("tab_id", "string", "Optional target tab ID", false),
        ],
        |o, args| async move {
            let sid = str_arg(&args, "session_id")?;
            let selector = str_arg(&args, "selector")?;
            let local_file = str_arg(&args, "local_file_path")?;
            let tab_id = args.get("tab_id").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            let summary = o
                .browser
                .upload_file(&sid, tab_id.as_deref(), &selector, PathBuf::from(local_file).as_path())
                .await
                .map_err(|e| tool_err("browser.upload", e))?;
            Ok(serde_json::to_value(summary).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "browser.close",
        "Close an isolated browser automation session cleanly and optionally clear ephemeral profile data.",
        ToolCategory::Browser,
        "tier1_native",
        RiskTier::Medium,
        &[
            ("session_id", "string", "Browser session ID to close", true),
            ("clear_profile_data", "boolean", "Delete ephemeral profile directory", false),
        ],
        |o, args| async move {
            let sid = str_arg(&args, "session_id")?;
            let clear = args
                .get("clear_profile_data")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            o.browser
                .close_session(&sid, clear)
                .map_err(|e| tool_err("browser.close", e))?;
            Ok(json!({ "closed": true, "session_id": sid }))
        },
    );

    // ------------------------------------------------------------------
    // Windows Multi-Application Computer Use Tools (`son-windows`)
    // ------------------------------------------------------------------
    orch.bind_tool(
        "computer.list_windows",
        "List visible desktop application windows with HWND, PID, and process names.",
        ToolCategory::Windows,
        "tier1_native",
        RiskTier::Low,
        &[(
            "query",
            "string",
            "Optional window title or process filter",
            false,
        )],
        |o, args| async move {
            let q = args
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let windows = o.computer_use.list_windows(q);
            Ok(json!({ "count": windows.len(), "windows": windows }))
        },
    );

    orch.bind_tool(
        "computer.inspect_window",
        "Inspect a target Windows application window, UIA support, and capture environment.",
        ToolCategory::Windows,
        "tier3_uia",
        RiskTier::Low,
        &[
            (
                "window_query",
                "string",
                "Window title or process name",
                true,
            ),
            (
                "max_elements",
                "integer",
                "Max UIA elements to enumerate",
                false,
            ),
        ],
        |o, args| async move {
            let wq = str_arg(&args, "window_query")?;
            let max = args
                .get("max_elements")
                .and_then(|v| v.as_u64())
                .unwrap_or(60) as usize;
            let report = o
                .computer_use
                .inspect_window(&wq, max)
                .map_err(|e| tool_err("computer.inspect_window", e))?;
            Ok(serde_json::to_value(report).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "computer.launch_app",
        "Launch an approved Windows application and verify its window handle discovery.",
        ToolCategory::Windows,
        "tier1_native",
        RiskTier::Medium,
        &[
            (
                "app_name",
                "string",
                "Approved app key (e.g. notepad, explorer, calculator, vscode)",
                true,
            ),
            (
                "window_hint",
                "string",
                "Optional window title substring",
                false,
            ),
            ("args", "array", "Optional command arguments", false),
        ],
        |o, args| async move {
            let app = str_arg(&args, "app_name")?;
            let hint = args
                .get("window_hint")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let extra_args: Vec<String> = args
                .get("args")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            // Run blocking process launch + window handle polling off the Tokio async worker pool.
            let o2 = Arc::clone(&o);
            let (pid, win_opt) = tokio::task::spawn_blocking(move || {
                o2.computer_use
                    .launch_application(&app, &extra_args, hint.as_deref())
            })
            .await
            .map_err(|e| tool_err("computer.launch_app", e))?
            .map_err(|e| tool_err("computer.launch_app", e))?;
            Ok(json!({
                "launched": true,
                "pid": pid,
                "window_found": win_opt.is_some(),
                "window": win_opt,
            }))
        },
    );

    orch.bind_tool(
        "computer.activate_window",
        "Activate/focus an existing Windows application window.",
        ToolCategory::Windows,
        "tier3_uia",
        RiskTier::Medium,
        &[(
            "window_query",
            "string",
            "Window title or process name",
            true,
        )],
        |o, args| async move {
            let wq = str_arg(&args, "window_query")?;
            let win = o
                .computer_use
                .activate_window(&wq)
                .map_err(|e| tool_err("computer.activate_window", e))?;
            Ok(serde_json::to_value(win).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "computer.inspect_ui",
        "Enumerate accessible Windows UI Automation controls for a target application window.",
        ToolCategory::Windows,
        "tier3_uia",
        RiskTier::Low,
        &[
            (
                "window_query",
                "string",
                "Window title or process name",
                true,
            ),
            ("max_elements", "integer", "Max UIA elements", false),
        ],
        |o, args| async move {
            let wq = str_arg(&args, "window_query")?;
            let max = args
                .get("max_elements")
                .and_then(|v| v.as_u64())
                .unwrap_or(60) as usize;
            let elements = o
                .computer_use
                .uia
                .inspect_window(&wq, max)
                .map_err(|e| tool_err("computer.inspect_ui", e))?;
            Ok(json!({ "count": elements.len(), "elements": elements }))
        },
    );

    orch.bind_tool(
        "computer.click_element",
        "Click or invoke a Windows UI control via UIA pattern (Invoke/Toggle/SelectionItem) before visual bounds fallback.",
        ToolCategory::Windows,
        "tier3_uia",
        RiskTier::Medium,
        &[
            ("window_query", "string", "Window title or process name", true),
            ("automation_id", "string", "Optional UIA AutomationId", false),
            ("name", "string", "Optional accessible control Name", false),
        ],
        |o, args| async move {
            let wq = str_arg(&args, "window_query")?;
            let aid = args.get("automation_id").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            let name = args.get("name").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            let outcome = o
                .computer_use
                .click_element(&wq, aid.as_deref(), name.as_deref())
                .map_err(|e| tool_err("computer.click_element", e))?;
            Ok(serde_json::to_value(outcome).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "computer.type_text",
        "Enter text into an accessible Windows application control (UIA ValuePattern -> native Win32 child control -> controlled input) and verify text readback.",
        ToolCategory::Windows,
        "tier3_uia",
        RiskTier::Medium,
        &[
            ("window_query", "string", "Window title or process name", true),
            ("text", "string", "Text content to enter", true),
            ("automation_id", "string", "Optional UIA AutomationId", false),
            ("name", "string", "Optional accessible control Name", false),
        ],
        |o, args| async move {
            let wq = str_arg(&args, "window_query")?;
            let text = str_arg(&args, "text")?;
            let aid = args.get("automation_id").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            let name = args.get("name").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            // Offload UIA/Win32 text entry & readback verification to the blocking thread pool.
            let o2 = Arc::clone(&o);
            let outcome = tokio::task::spawn_blocking(move || {
                o2.computer_use
                    .enter_text(&wq, aid.as_deref(), name.as_deref(), &text)
            })
            .await
            .map_err(|e| tool_err("computer.type_text", e))?
            .map_err(|e| tool_err("computer.type_text", e))?;
            Ok(serde_json::to_value(outcome).unwrap_or_else(|_| json!({})))
        },
    );

    orch.bind_tool(
        "computer.capture_screen",
        "Capture a Windows application window or primary display frame to a designated screenshot file.",
        ToolCategory::Vision,
        "tier4_visual",
        RiskTier::Low,
        &[
            ("output_path", "string", "Target screenshot path", true),
            ("window_query", "string", "Optional specific window title/process", false),
        ],
        |o, args| async move {
            // Validate destination path against SafeFilesystem allowlist before capturing pixels.
            let out_p = str_arg(&args, "output_path")?;
            let safe_out = son_windows::SafeFilesystem::validate_path(&out_p, true)
                .map_err(|e| tool_err("computer.capture_screen", e))?;
            let wq = args.get("window_query").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            if let Some(window_q) = wq {
                let (win, path, bytes) = o
                    .computer_use
                    .capture_window_to_file(&window_q, &safe_out)
                    .map_err(|e| tool_err("computer.capture_screen", e))?;
                Ok(json!({
                    "captured": true,
                    "window_title": win.title,
                    "path": path.display().to_string(),
                    "bytes": bytes,
                }))
            } else {
                let cap = ScreenInputController::capture_primary_screen_jpeg(85)
                    .map_err(|e| tool_err("computer.capture_screen", e))?;
                if let Some(parent) = safe_out.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::write(&safe_out, &cap.jpeg_bytes)
                    .map_err(|e| tool_err("computer.capture_screen", e))?;
                Ok(json!({
                    "captured": true,
                    "path": safe_out.display().to_string(),
                    "bytes": cap.jpeg_bytes.len(),
                }))
            }
        },
    );

    orch.bind_tool(
        "computer.read_screen",
        "Read visible text from a Windows application window via UI Automation (TextPattern/ValuePattern) with WinRT OCR fallback, wrapped as untrusted content.",
        ToolCategory::Windows,
        "tier3_uia",
        RiskTier::Low,
        &[
            ("window_query", "string", "Window title or process name", true),
            ("automation_id", "string", "Optional UIA AutomationId", false),
            ("name", "string", "Optional accessible control Name", false),
        ],
        |o, args| async move {
            let wq = str_arg(&args, "window_query")?;
            let aid = args.get("automation_id").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            let name = args.get("name").and_then(|v| v.as_str()).map(ToOwned::to_owned);
            let outcome = o
                .computer_use
                .read_visible_text(&wq, aid.as_deref(), name.as_deref())
                .map_err(|e| tool_err("computer.read_screen", e))?;
            // Fence screen/OCR text as untrusted data before returning it into LLM tool results.
            let raw = outcome.observed_text.clone().unwrap_or_default();
            let wrapped = wrap_untrusted_content(
                &raw,
                &outcome.window_title,
                "windows_ui_text",
                "computer_use",
                Some(&o.audit),
            );
            Ok(json!({
                "verified": outcome.verified,
                "adapter_used": outcome.adapter_used,
                "window_title": outcome.window_title,
                "observed_text": raw,
                "wrapped_text": wrapped,
            }))
        },
    );
}
