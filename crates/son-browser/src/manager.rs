//! Isolated Chromium session lifecycle, CDP DOM/action execution, and crash recovery.
//!
//! # Role in SON
//! `BrowserManager` is the primary facade of `son-browser`. It launches isolated Chromium-family
//! processes, manages multi-tab CDP WebSocket connections, runs DOM observations and verified
//! interactions (`navigate`, `click`, `fill`, `select_option`, `scroll`, `press_key`), captures
//! bounded screenshots, coordinates safe downloads/uploads, and reconciles crashed sessions.
//!
//! # Data Flow
//! 1. `launch_session` allocates a free loopback debug port, creates an ephemeral or named
//!    isolated `--user-data-dir`, spawns Chromium with extensions/sync disabled, and polls
//!    `/json/version` until CDP is ready.
//! 2. `get_or_connect_tab` attaches a `CdpConnection` with `Fetch.enable` (`Document` stage) so
//!    `BrowserNetworkPolicy` inspects document requests and redirects before they hit the network.
//! 3. `navigate` and `click` also revalidate the post-navigation `location.href` and reset to
//!    `about:blank` if a client-side redirect crossed domains or targeted a restricted IP.
//! 4. `inspect_page` extracts capped DOM text + interactive elements, runs prompt-injection
//!    detection, wraps text via `son_security::wrap_untrusted_content`, and flags CAPTCHA/MFA gates.
//!
//! # Security & Concurrency Invariants
//! - Sessions (`MAX_BROWSER_SESSIONS`) and tabs (`MAX_TABS_PER_SESSION`) are bounded to contain
//!   resource usage; screenshots are pruned per-session (`MAX_RETAINED_SCREENSHOTS`).
//! - State maps (`sessions`, `browser_ws`, `tab_ws`) use `DashMap` with per-session `RwLock`/`Mutex`
//!   and an `AtomicBool` (`in_flight_non_idempotent`) so crash recovery refuses automatic relaunch
//!   when a form submit or file transfer was mid-flight.
//! - `Drop` kills and cleans up all active browser child processes.

use crate::cdp::{fetch_browser_ws_url, fetch_page_targets, CdpConnection};
use crate::credentials::{
    BrowserCredentialBroker, BrowserJobHandle, PersistentProfileRegistry,
};
use crate::discovery::{detect_installed_browsers, select_preferred_browser, BrowserKind};
use crate::error::BrowserError;
use crate::policy::{
    detect_captcha_or_mfa_indicators, sanitize_url_for_audit, BrowserNetworkPolicy,
};
use crate::transfers::{
    download_safely, validate_upload_target, DownloadOutcome, UploadApprovalSummary,
    DEFAULT_MAX_DOWNLOAD_BYTES,
};
use base64::Engine;
use chrono::Utc;
use dashmap::DashMap;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_security::audit::{AuditEventInput, SecurityAuditLogger};
use son_security::{detect_prompt_injection, wrap_untrusted_content};
use std::collections::BTreeMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Hard cap on simultaneous isolated Chromium sessions managed by one `BrowserManager`.
pub const MAX_BROWSER_SESSIONS: usize = 2;
/// Maximum open tabs allowed inside a single browser session.
pub const MAX_TABS_PER_SESSION: usize = 6;
/// Default character cap on extracted `document.body.innerText` during page observation.
pub const MAX_DOM_TEXT_CHARS: usize = 16_000;
/// Maximum PNG screenshots retained per session before oldest files are deleted.
pub const MAX_RETAINED_SCREENSHOTS: usize = 8;

/// Configuration options for launching a new isolated browser session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaunchSessionOptions {
    pub preferred_browser: Option<BrowserKind>,
    #[serde(default = "default_true")]
    pub headless: bool,
    pub persistent_profile_name: Option<String>,
    #[serde(default)]
    pub network_policy: BrowserNetworkPolicy,
}

impl Default for LaunchSessionOptions {
    fn default() -> Self {
        Self {
            preferred_browser: None,
            headless: true,
            persistent_profile_name: None,
            network_policy: BrowserNetworkPolicy::default(),
        }
    }
}

fn default_true() -> bool {
    true
}

/// Lifecycle state of a managed Chromium child process.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Active,
    Crashed,
    Closed,
}

/// Metadata describing an open page tab inside a browser session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserTabInfo {
    pub tab_id: String,
    pub title: String,
    pub url: String,
    pub is_active: bool,
}

/// Public snapshot of a managed browser session's identity, process status, and active tab.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserSessionInfo {
    pub session_id: String,
    pub browser_kind: BrowserKind,
    pub executable_path: String,
    pub profile_dir: String,
    pub is_persistent: bool,
    pub debug_port: u16,
    pub pid: u32,
    pub state: SessionState,
    pub active_tab_id: Option<String>,
    pub current_url: Option<String>,
    pub tab_count: usize,
    pub created_at: String,
}

/// Compact DOM summary of an interactive control discovered by `inspect_page`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteractiveElementInfo {
    pub kind: String,
    pub selector: String,
    pub text: String,
    pub input_type: String,
    pub href: String,
}

/// Structured, prompt-injection-isolated observation of a loaded web page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageObservation {
    pub session_id: String,
    pub tab_id: String,
    pub url: String,
    pub title: String,
    pub visible_text_wrapped: String,
    pub prompt_injection_detected: bool,
    pub injection_rules: Vec<String>,
    pub buttons: Vec<InteractiveElementInfo>,
    pub links: Vec<InteractiveElementInfo>,
    pub inputs: Vec<InteractiveElementInfo>,
    pub selects: Vec<InteractiveElementInfo>,
    pub visible_errors: Vec<String>,
    pub ax_node_count: usize,
    pub captcha_or_mfa_detected: Option<String>,
}

/// Confirmation returned by mutating browser actions (`click`, `fill`, `select`, `scroll`, `press_key`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserActionVerification {
    pub verified: bool,
    pub action: String,
    pub detail: String,
    pub current_url: String,
    pub page_title: String,
}

// Per-session mutable runtime state held behind Arc in `BrowserManager::sessions`.
struct SessionRuntime {
    info: RwLock<BrowserSessionInfo>,
    options: LaunchSessionOptions,
    child: Mutex<Option<Child>>,
    _job_object: Mutex<Option<BrowserJobHandle>>,
    screenshots: Mutex<Vec<PathBuf>>,
    in_flight_non_idempotent: AtomicBool,
}

/// Summary returned by `BrowserManager::reconcile_sessions` after probing child process liveness.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowserRecoveryReport {
    pub active_sessions: usize,
    pub crashed_sessions: Vec<String>,
    pub skipped_unsafe_recovery: Vec<String>,
}

/// Manages isolated Chromium CDP browser sessions, tabs, SSRF/network guardrails,
/// prompt-injection isolation, safe file downloads/uploads, and crash recovery.
pub struct BrowserManager {
    data_dir: PathBuf,
    screenshots_dir: PathBuf,
    audit: Arc<SecurityAuditLogger>,
    sessions: DashMap<String, Arc<SessionRuntime>>,
    browser_ws: DashMap<String, Arc<CdpConnection>>,
    tab_ws: DashMap<String, Arc<CdpConnection>>,
    profile_registry: Arc<PersistentProfileRegistry>,
    credential_broker: Arc<BrowserCredentialBroker>,
}

impl std::fmt::Debug for BrowserManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserManager")
            .field("data_dir", &self.data_dir)
            .field("active_sessions", &self.sessions.len())
            .finish()
    }
}

impl BrowserManager {
    /// Initialize a `BrowserManager` and ensure profile, download, and screenshot directories exist.
    pub fn new(
        data_dir: impl AsRef<Path>,
        screenshots_dir: impl AsRef<Path>,
        audit: Arc<SecurityAuditLogger>,
    ) -> Self {
        let _ = fs::create_dir_all(data_dir.as_ref().join("browser_profiles"));
        let _ = fs::create_dir_all(data_dir.as_ref().join("downloads"));
        let _ = fs::create_dir_all(screenshots_dir.as_ref());
        Self {
            data_dir: data_dir.as_ref().to_path_buf(),
            screenshots_dir: screenshots_dir.as_ref().to_path_buf(),
            audit,
            sessions: DashMap::new(),
            browser_ws: DashMap::new(),
            tab_ws: DashMap::new(),
            profile_registry: Arc::new(PersistentProfileRegistry::open(data_dir.as_ref())),
            credential_broker: Arc::new(BrowserCredentialBroker::open(data_dir.as_ref())),
        }
    }

    pub fn profile_registry(&self) -> &PersistentProfileRegistry {
        &self.profile_registry
    }

    pub fn credential_broker(&self) -> &BrowserCredentialBroker {
        &self.credential_broker
    }

    /// Returns honest Windows Job Object + profile isolation posture for the browser runtime.
    pub fn isolation_posture(&self) -> son_windows::IsolationPostureReport {
        son_windows::describe_isolation_posture(
            "browser_cdp",
            son_windows::IsolationLevel::DedicatedPersistentBrowserProfile,
        )
    }

    pub fn installed_browsers(&self) -> Vec<crate::discovery::InstalledBrowser> {
        detect_installed_browsers()
    }

    /// Launch a new Chromium session inside an isolated profile directory (never importing user cookies/extensions).
    pub async fn launch_session(
        &self,
        options: LaunchSessionOptions,
    ) -> Result<BrowserSessionInfo, BrowserError> {
        self.refresh_all_process_states();
        let active_count = self
            .sessions
            .iter()
            .filter(|e| e.info.read().state == SessionState::Active)
            .count();
        if active_count >= MAX_BROWSER_SESSIONS {
            return Err(BrowserError::SessionLimitReached(MAX_BROWSER_SESSIONS));
        }

        let browser = select_preferred_browser(options.preferred_browser)
            .ok_or(BrowserError::NoBrowserInstalled)?;

        let session_id = format!("brsess_{}", Uuid::new_v4().simple());
        let (profile_dir, is_persistent) = match options.persistent_profile_name.as_deref() {
            Some(name) if !name.trim().is_empty() => {
                let clean = sanitize_profile_segment(name);
                let _ = self.profile_registry.register_or_touch(
                    &clean,
                    "active_profile",
                    Some(name.trim()),
                    &[],
                );
                (
                    self.data_dir
                        .join("browser_profiles")
                        .join("persistent")
                        .join(clean),
                    true,
                )
            }
            _ => (
                self.data_dir.join("browser_profiles").join(&session_id),
                false,
            ),
        };
        fs::create_dir_all(&profile_dir)?;

        // Harden Chromium launch: isolated profile, no extensions/sync/background networking.
        let debug_port = allocate_free_loopback_port()?;
        let mut cmd = Command::new(&browser.executable_path);
        cmd.arg(format!("--remote-debugging-port={debug_port}"))
            .arg(format!("--user-data-dir={}", profile_dir.display()))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-extensions")
            .arg("--disable-sync")
            .arg("--disable-default-apps")
            .arg("--disable-background-networking")
            .arg("--disable-popup-blocking")
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        if options.headless {
            cmd.arg("--headless=new").arg("--disable-gpu");
        }

        let mut child = cmd.spawn().map_err(BrowserError::Io)?;
        let pid = child.id();

        // Wait up to 8s for DevTools HTTP /json/version on loopback.
        let mut ws_url_opt = None;
        for _ in 0..40 {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(BrowserError::CdpError(format!(
                    "Browser exited early during launch with status {status}."
                )));
            }
            if let Ok(ws) = fetch_browser_ws_url(debug_port).await {
                ws_url_opt = Some(ws);
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        let Some(ws_url) = ws_url_opt else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(BrowserError::Timeout("browser.launch".into(), 8.0));
        };

        let browser_conn = Arc::new(CdpConnection::connect(&ws_url).await?);
        let targets = fetch_page_targets(debug_port).await.unwrap_or_default();
        let active_tab_id = targets.first().map(|t| t.id.clone());

        let info = BrowserSessionInfo {
            session_id: session_id.clone(),
            browser_kind: browser.kind,
            executable_path: browser.executable_path.display().to_string(),
            profile_dir: profile_dir.display().to_string(),
            is_persistent,
            debug_port,
            pid,
            state: SessionState::Active,
            active_tab_id: active_tab_id.clone(),
            current_url: Some("about:blank".to_string()),
            tab_count: targets.len(),
            created_at: Utc::now().to_rfc3339(),
        };

        let job_object = son_windows::WinJobObject::create(son_windows::JobObjectLimits {
            kill_on_job_close: true,
            memory_limit_mb: Some(2048),
            active_process_limit: None,
        })
        .ok()
        .and_then(|j| j.assign_pid(pid).ok().map(|_| j));

        let runtime = Arc::new(SessionRuntime {
            info: RwLock::new(info.clone()),
            options,
            child: Mutex::new(Some(child)),
            _job_object: Mutex::new(job_object),
            screenshots: Mutex::new(Vec::new()),
            in_flight_non_idempotent: AtomicBool::new(false),
        });

        self.sessions.insert(session_id.clone(), runtime);
        self.browser_ws.insert(session_id.clone(), browser_conn);
        if let Some(tid) = active_tab_id {
            let _ = self.get_or_connect_tab(&session_id, Some(&tid)).await;
        }

        self.log_browser_audit(
            "BROWSER_SESSION_LAUNCHED",
            &session_id,
            None,
            "LOW",
            "SUCCESS",
            json!({ "kind": browser.kind.as_str(), "headless": headless_flag(&self.sessions, &session_id) }),
        );

        Ok(info)
    }

    /// List all tracked sessions after refreshing child-process liveness.
    pub fn list_sessions(&self) -> Vec<BrowserSessionInfo> {
        self.refresh_all_process_states();
        self.sessions
            .iter()
            .map(|e| e.info.read().clone())
            .collect()
    }

    /// Return current session metadata after verifying the Chromium process has not exited.
    pub fn get_session_info(&self, session_id: &str) -> Result<BrowserSessionInfo, BrowserError> {
        self.refresh_process_state(session_id)?;
        let entry = self
            .sessions
            .get(session_id)
            .ok_or_else(|| BrowserError::SessionNotFound(session_id.to_string()))?;
        let out = entry.info.read().clone();
        Ok(out)
    }

    /// List open page targets for an active session with audit-sanitized URLs.
    pub async fn list_tabs(&self, session_id: &str) -> Result<Vec<BrowserTabInfo>, BrowserError> {
        let info = self.get_session_info(session_id)?;
        if info.state != SessionState::Active {
            return Err(BrowserError::ProcessCrashed(session_id.to_string()));
        }
        let targets = fetch_page_targets(info.debug_port).await?;
        Ok(targets
            .into_iter()
            .map(|t| BrowserTabInfo {
                is_active: info.active_tab_id.as_deref() == Some(t.id.as_str()),
                tab_id: t.id,
                title: t.title,
                url: sanitize_url_for_audit(&t.url),
            })
            .collect())
    }

    /// Open a new tab (enforcing `MAX_TABS_PER_SESSION` and URL policy) and make it active.
    pub async fn new_tab(
        &self,
        session_id: &str,
        initial_url: Option<&str>,
    ) -> Result<BrowserTabInfo, BrowserError> {
        let info = self.get_session_info(session_id)?;
        if info.state != SessionState::Active {
            return Err(BrowserError::ProcessCrashed(session_id.to_string()));
        }
        let existing = fetch_page_targets(info.debug_port).await?;
        if existing.len() >= MAX_TABS_PER_SESSION {
            return Err(BrowserError::CdpError(format!(
                "Tab limit reached (max {MAX_TABS_PER_SESSION} tabs per session)."
            )));
        }

        let target_url = match initial_url {
            Some(u) if !u.trim().is_empty() && u.trim() != "about:blank" => {
                let rt = self
                    .sessions
                    .get(session_id)
                    .ok_or_else(|| BrowserError::SessionNotFound(session_id.into()))?;
                rt.options
                    .network_policy
                    .validate_navigation_url(u, true, Some(&self.audit))?
                    .url
                    .to_string()
            }
            _ => "about:blank".to_string(),
        };

        let bws = self
            .browser_ws
            .get(session_id)
            .ok_or_else(|| BrowserError::SessionNotFound(session_id.into()))?
            .clone();
        let created = bws
            .send(
                "Target.createTarget",
                json!({ "url": "about:blank" }),
                Duration::from_secs(10),
            )
            .await?;
        let new_id = created
            .get("targetId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| BrowserError::CdpError("Target.createTarget missing targetId".into()))?
            .to_string();

        self.set_active_tab_id(session_id, &new_id, Some("about:blank"));
        let _ = self.get_or_connect_tab(session_id, Some(&new_id)).await?;
        if target_url != "about:blank" {
            let _ = self.navigate(session_id, Some(&new_id), &target_url, 15.0).await?;
        }

        Ok(BrowserTabInfo {
            tab_id: new_id,
            title: String::new(),
            url: sanitize_url_for_audit(&target_url),
            is_active: true,
        })
    }

    /// Activate an existing tab target by ID and update the session's active tab pointer.
    pub async fn switch_tab(
        &self,
        session_id: &str,
        tab_id: &str,
    ) -> Result<BrowserTabInfo, BrowserError> {
        let info = self.get_session_info(session_id)?;
        let targets = fetch_page_targets(info.debug_port).await?;
        let found = targets
            .into_iter()
            .find(|t| t.id == tab_id)
            .ok_or_else(|| BrowserError::TabNotFound(tab_id.to_string()))?;

        let bws = self
            .browser_ws
            .get(session_id)
            .ok_or_else(|| BrowserError::SessionNotFound(session_id.into()))?
            .clone();
        bws.send(
            "Target.activateTarget",
            json!({ "targetId": tab_id }),
            Duration::from_secs(5),
        )
        .await?;

        self.set_active_tab_id(session_id, tab_id, Some(&found.url));
        Ok(BrowserTabInfo {
            tab_id: found.id,
            title: found.title,
            url: sanitize_url_for_audit(&found.url),
            is_active: true,
        })
    }

    /// Close a tab target via CDP and drop its cached page WebSocket connection.
    pub async fn close_tab(&self, session_id: &str, tab_id: &str) -> Result<(), BrowserError> {
        let _ = self.get_session_info(session_id)?;
        let bws = self
            .browser_ws
            .get(session_id)
            .ok_or_else(|| BrowserError::SessionNotFound(session_id.into()))?
            .clone();
        bws.send(
            "Target.closeTarget",
            json!({ "targetId": tab_id }),
            Duration::from_secs(5),
        )
        .await?;
        self.tab_ws.remove(&format!("{session_id}:{tab_id}"));
        Ok(())
    }

    /// Navigate with mandatory SSRF/network validation BEFORE request and redirect revalidation AFTER load.
    pub async fn navigate(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
        raw_url: &str,
        timeout_secs: f64,
    ) -> Result<PageObservation, BrowserError> {
        let policy = self.session_policy(session_id)?;
        let validated = policy.validate_navigation_url(raw_url, true, Some(&self.audit))?;
        let target_url = validated.url.to_string();

        let (resolved_tab_id, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let timeout = Duration::from_secs_f64(timeout_secs.clamp(3.0, 60.0));
        let _ = conn.send("Page.enable", json!({}), timeout).await;
        conn.prepare_navigation(Some(&target_url));

        let nav_res = conn
            .send("Page.navigate", json!({ "url": target_url }), timeout)
            .await?;
        // Reset tab to about:blank if the pre-connect Fetch interceptor blocked a redirect.
        if let Some((blocked_to, reason)) = conn.take_blocked_navigation() {
            let _ = conn
                .send(
                    "Page.navigate",
                    json!({ "url": "about:blank" }),
                    Duration::from_secs(3),
                )
                .await;
            return Err(BrowserError::RedirectBlocked {
                from: target_url,
                to: blocked_to,
                reason,
            });
        }
        if let Some(err_txt) = nav_res.get("errorText").and_then(|v| v.as_str()) {
            return Err(BrowserError::CdpError(format!(
                "Navigation error: {err_txt}"
            )));
        }

        // Wait up to 6s for document readyState interactive/complete.
        self.wait_for_ready(&conn, Duration::from_secs(6)).await;

        let obs = self
            .inspect_page(session_id, Some(&resolved_tab_id), None)
            .await?;

        // Revalidate actual resulting URL against redirect & SSRF policy.
        if obs.url != "about:blank" {
            if let Err(e) =
                policy.validate_redirect(&target_url, &obs.url, false, true, Some(&self.audit))
            {
                let _ = conn
                    .send(
                        "Page.navigate",
                        json!({ "url": "about:blank" }),
                        Duration::from_secs(3),
                    )
                    .await;
                return Err(e);
            }
        }

        if let Some(challenge) = obs.captcha_or_mfa_detected.clone() {
            return Err(BrowserError::CaptchaOrMfaRequired(challenge));
        }

        self.set_active_tab_id(session_id, &resolved_tab_id, Some(&obs.url));
        Ok(obs)
    }

    /// Step backward one entry in the tab's CDP navigation history and observe the resulting page.
    pub async fn go_back(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
    ) -> Result<PageObservation, BrowserError> {
        let (tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let hist = conn
            .send(
                "Page.getNavigationHistory",
                json!({}),
                Duration::from_secs(5),
            )
            .await?;
        let idx = hist
            .get("currentIndex")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if idx <= 0 {
            return Err(BrowserError::VerificationFailed(
                "No previous entry in tab navigation history.".to_string(),
            ));
        }
        let entries = hist
            .get("entries")
            .and_then(|v| v.as_array())
            .ok_or_else(|| BrowserError::CdpError("Missing navigation entries".into()))?;
        let prev = entries
            .get((idx - 1) as usize)
            .ok_or_else(|| BrowserError::CdpError("Missing previous entry".into()))?;
        let entry_id = prev.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
        conn.send(
            "Page.navigateToHistoryEntry",
            json!({ "entryId": entry_id }),
            Duration::from_secs(8),
        )
        .await?;
        self.wait_for_ready(&conn, Duration::from_secs(5)).await;
        self.inspect_page(session_id, Some(&tid), None).await
    }

    /// Step forward one entry in the tab's CDP navigation history and observe the resulting page.
    pub async fn go_forward(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
    ) -> Result<PageObservation, BrowserError> {
        let (tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let hist = conn
            .send(
                "Page.getNavigationHistory",
                json!({}),
                Duration::from_secs(5),
            )
            .await?;
        let idx = hist
            .get("currentIndex")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let entries = hist
            .get("entries")
            .and_then(|v| v.as_array())
            .ok_or_else(|| BrowserError::CdpError("Missing navigation entries".into()))?;
        let next = entries.get((idx + 1) as usize).ok_or_else(|| {
            BrowserError::VerificationFailed("No forward entry in tab navigation history.".into())
        })?;
        let entry_id = next.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
        conn.send(
            "Page.navigateToHistoryEntry",
            json!({ "entryId": entry_id }),
            Duration::from_secs(8),
        )
        .await?;
        self.wait_for_ready(&conn, Duration::from_secs(5)).await;
        self.inspect_page(session_id, Some(&tid), None).await
    }

    /// Reload the active or specified tab and return a fresh `PageObservation`.
    pub async fn refresh(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
    ) -> Result<PageObservation, BrowserError> {
        let (tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        conn.send("Page.reload", json!({}), Duration::from_secs(10))
            .await?;
        self.wait_for_ready(&conn, Duration::from_secs(5)).await;
        self.inspect_page(session_id, Some(&tid), None).await
    }

    /// Observe DOM structure, capped visible text wrapped as untrusted content, interactive elements, and optional AX tree size.
    pub async fn inspect_page(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
        max_text_chars: Option<usize>,
    ) -> Result<PageObservation, BrowserError> {
        let (tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let cap = max_text_chars
            .unwrap_or(MAX_DOM_TEXT_CHARS)
            .clamp(256, 32_000);

        let js = format!(
            r#"(() => {{
                const q = (sel, lim) => Array.from(document.querySelectorAll(sel)).slice(0, lim);
                const mkSel = (el, i) => el.id ? ('#' + el.id) : (el.name ? (el.tagName.toLowerCase() + '[name="' + el.name + '"]') : (el.tagName.toLowerCase() + ':nth-of-type(' + (i + 1) + ')'));
                const txt = (el) => ((el.innerText || el.value || el.getAttribute('aria-label') || '').trim()).slice(0, 120);
                const buttons = q('button, input[type="button"], input[type="submit"], [role="button"]', 25).map((e,i) => ({{ kind: 'button', selector: mkSel(e,i), text: txt(e), input_type: e.type || '', href: '' }}));
                const links = q('a[href]', 25).map((e,i) => ({{ kind: 'link', selector: mkSel(e,i), text: txt(e), input_type: '', href: e.getAttribute('href') || '' }}));
                const inputs = q('input:not([type="hidden"]):not([type="button"]):not([type="submit"]), textarea', 25).map((e,i) => ({{ kind: 'input', selector: mkSel(e,i), text: e.placeholder || e.name || '', input_type: e.type || 'text', href: '' }}));
                const selects = q('select', 15).map((e,i) => ({{ kind: 'select', selector: mkSel(e,i), text: txt(e), input_type: 'select', href: '' }}));
                const errs = q('[role="alert"], .error, .alert-danger', 10).map(e => txt(e)).filter(Boolean);
                const bodyText = (document.body ? (document.body.innerText || '') : '').slice(0, {cap});
                return {{ url: location.href, title: document.title || '', visible_text: bodyText, buttons, links, inputs, selects, errors: errs }};
            }})()"#
        );

        let eval = self.eval_value(&conn, &js, Duration::from_secs(8)).await?;
        let ax_count = conn
            .send(
                "Accessibility.getFullAXTree",
                json!({ "depth": 3 }),
                Duration::from_secs(3),
            )
            .await
            .ok()
            .and_then(|v| v.get("nodes").and_then(|n| n.as_array()).map(Vec::len))
            .unwrap_or(0);

        let url = eval
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("about:blank")
            .to_string();
        let title = eval
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let raw_text = eval
            .get("visible_text")
            .and_then(|v| v.as_str())
            .unwrap_or_default();

        // Wrap DOM text as untrusted data and check for prompt injection or CAPTCHA/MFA gates.
        let (inj_found, inj_rules) = detect_prompt_injection(raw_text);
        let safe_src = sanitize_url_for_audit(&url);
        let wrapped = wrap_untrusted_content(
            raw_text,
            &safe_src,
            "browser_dom",
            session_id,
            Some(&self.audit),
        );
        let captcha = detect_captcha_or_mfa_indicators(&title, &url, raw_text);

        Ok(PageObservation {
            session_id: session_id.to_string(),
            tab_id: tid,
            url,
            title,
            visible_text_wrapped: wrapped,
            prompt_injection_detected: inj_found,
            injection_rules: inj_rules.into_iter().map(ToOwned::to_owned).collect(),
            buttons: parse_elements(eval.get("buttons")),
            links: parse_elements(eval.get("links")),
            inputs: parse_elements(eval.get("inputs")),
            selects: parse_elements(eval.get("selects")),
            visible_errors: eval
                .get("errors")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            ax_node_count: ax_count,
            captcha_or_mfa_detected: captcha,
        })
    }

    /// Click an element by CSS selector or visible text and verify target presence + post-click state.
    pub async fn click(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
        selector: Option<&str>,
        text: Option<&str>,
    ) -> Result<BrowserActionVerification, BrowserError> {
        let (_tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let sel_json =
            serde_json::to_string(&selector.unwrap_or_default()).unwrap_or_else(|_| "\"\"".into());
        let txt_json =
            serde_json::to_string(&text.unwrap_or_default()).unwrap_or_else(|_| "\"\"".into());

        let js = format!(
            r#"(() => {{
                const sel = {sel_json};
                const txt = {txt_json}.trim().toLowerCase();
                let el = sel ? document.querySelector(sel) : null;
                if (!el && txt) {{
                    const cands = Array.from(document.querySelectorAll('button, a, input[type="button"], input[type="submit"], [role="button"]'));
                    el = cands.find(e => (e.innerText || e.value || e.getAttribute('aria-label') || '').trim().toLowerCase().includes(txt));
                }}
                if (!el) return {{ found: false }};
                const beforeUrl = location.href;
                el.scrollIntoView({{ block: 'center' }});
                el.focus();
                el.click();
                return {{ found: true, tag: el.tagName, beforeUrl, immediateUrl: location.href }};
            }})()"#
        );

        let res = self.eval_value(&conn, &js, Duration::from_secs(8)).await?;
        if !res.get("found").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err(BrowserError::VerificationFailed(format!(
                "Click target not found (selector={selector:?}, text={text:?})."
            )));
        }

        tokio::time::sleep(Duration::from_millis(200)).await;
        self.wait_for_ready(&conn, Duration::from_secs(3)).await;

        let post = self
            .eval_value(
                &conn,
                "({ url: location.href, title: document.title || '' })",
                Duration::from_secs(4),
            )
            .await?;
        let cur_url = post
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let title = post
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();

        // Enforce redirect/network policy if click triggered cross-domain/private navigation.
        if let Some(before) = res.get("beforeUrl").and_then(|v| v.as_str()) {
            if before != cur_url && cur_url != "about:blank" {
                let policy = self.session_policy(session_id)?;
                if let Err(e) =
                    policy.validate_redirect(before, &cur_url, false, true, Some(&self.audit))
                {
                    let _ = conn
                        .send(
                            "Page.navigate",
                            json!({ "url": "about:blank" }),
                            Duration::from_secs(3),
                        )
                        .await;
                    return Err(e);
                }
            }
        }

        Ok(BrowserActionVerification {
            verified: true,
            action: "browser.click".to_string(),
            detail: format!(
                "Verified element located and clicked (selector={selector:?}, text={text:?})"
            ),
            current_url: cur_url,
            page_title: title,
        })
    }

    /// Inject a DPAPI-protected, origin-bound secret directly into a DOM input without exposing it to the LLM or logs.
    pub async fn fill_with_credential_broker(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
        selector: &str,
        binding_id: &str,
        approval_confirmed: bool,
    ) -> Result<BrowserActionVerification, BrowserError> {
        let (_tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let cur_url = self
            .eval_value(&conn, "location.href", Duration::from_secs(3))
            .await?
            .as_str()
            .unwrap_or_default()
            .to_string();
        let secret = self
            .credential_broker
            .resolve_secret_for_origin(binding_id, &cur_url, approval_confirmed)
            .map_err(|reason| BrowserError::PolicyBlocked {
                url: sanitize_url_for_audit(&cur_url),
                reason,
            })?;
        self.fill(session_id, tab_id, selector, &secret).await?;
        self.log_browser_audit(
            "BROWSER_CREDENTIAL_INJECTED",
            session_id,
            Some(&sanitize_url_for_audit(&cur_url)),
            "HIGH",
            "APPROVED",
            json!({ "binding_id": binding_id, "selector": selector, "value": "[REDACTED_CREDENTIAL]" }),
        );
        Ok(BrowserActionVerification {
            verified: true,
            action: "browser.fill_credential".to_string(),
            detail: format!("Injected DPAPI credential binding '{binding_id}' into '{selector}' (value redacted)."),
            current_url: cur_url,
            page_title: String::new(),
        })
    }

    /// Fill an input element and read back its DOM `.value` to verify the text is actually present.
    pub async fn fill(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
        selector: &str,
        value: &str,
    ) -> Result<BrowserActionVerification, BrowserError> {
        let (_tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let sel_json = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".into());
        let val_json = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into());

        let js = format!(
            r#"(() => {{
                const el = document.querySelector({sel_json});
                if (!el) return {{ found: false }};
                el.focus();
                el.value = {val_json};
                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                return {{ found: true, readback: el.value, url: location.href, title: document.title || '' }};
            }})()"#
        );

        let res = self.eval_value(&conn, &js, Duration::from_secs(6)).await?;
        if !res.get("found").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err(BrowserError::VerificationFailed(format!(
                "Input element '{selector}' not found."
            )));
        }
        let readback = res
            .get("readback")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if readback != value {
            return Err(BrowserError::VerificationFailed(format!(
                "Input '{selector}' readback verification failed."
            )));
        }

        Ok(BrowserActionVerification {
            verified: true,
            action: "browser.fill".to_string(),
            detail: format!(
                "Verified input '{selector}' contains expected value (len={})",
                value.len()
            ),
            current_url: res
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            page_title: res
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
        })
    }

    /// Select a `<select>` option by `value` or visible text and dispatch a bubbling `change` event.
    pub async fn select_option(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
        selector: &str,
        option_value: &str,
    ) -> Result<BrowserActionVerification, BrowserError> {
        let (_tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let sel_json = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".into());
        let opt_json = serde_json::to_string(option_value).unwrap_or_else(|_| "\"\"".into());

        let js = format!(
            r#"(() => {{
                const el = document.querySelector({sel_json});
                if (!el || el.tagName !== 'SELECT') return {{ found: false }};
                const target = {opt_json};
                let matched = false;
                for (const opt of el.options) {{
                    if (opt.value === target || opt.text.trim() === target) {{
                        el.value = opt.value;
                        matched = true;
                        break;
                    }}
                }}
                if (!matched) return {{ found: true, matched: false }};
                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                return {{ found: true, matched: true, selectedValue: el.value, url: location.href, title: document.title || '' }};
            }})()"#
        );

        let res = self.eval_value(&conn, &js, Duration::from_secs(6)).await?;
        if !res.get("found").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err(BrowserError::VerificationFailed(format!(
                "Select element '{selector}' not found."
            )));
        }
        if !res
            .get("matched")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            return Err(BrowserError::VerificationFailed(format!(
                "Option '{option_value}' not present in '{selector}'."
            )));
        }

        Ok(BrowserActionVerification {
            verified: true,
            action: "browser.select".to_string(),
            detail: format!("Verified select '{selector}' set cleanly"),
            current_url: res
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            page_title: res
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
        })
    }

    /// Scroll the viewport (`up`, `down`, `top`, `bottom`) and report the before/after Y offset.
    pub async fn scroll(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
        direction: &str,
        pixels: i32,
    ) -> Result<BrowserActionVerification, BrowserError> {
        let (_tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let dy = match direction.trim().to_ascii_lowercase().as_str() {
            "up" => -pixels.abs(),
            "top" => -100_000,
            "bottom" => 100_000,
            _ => pixels.abs(),
        };
        let js = format!(
            "(() => {{ const y0 = window.scrollY; window.scrollBy(0, {dy}); return {{ y0, y1: window.scrollY, url: location.href, title: document.title || '' }}; }})()"
        );
        let res = self.eval_value(&conn, &js, Duration::from_secs(4)).await?;
        let y0 = res.get("y0").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let y1 = res.get("y1").and_then(|v| v.as_f64()).unwrap_or(0.0);
        Ok(BrowserActionVerification {
            verified: true,
            action: "browser.scroll".to_string(),
            detail: format!("Scrolled {direction} ({y0:.0} -> {y1:.0} px)"),
            current_url: res
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            page_title: res
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
        })
    }

    /// Dispatch a safe allowlisted navigation/editing key (`Enter`, `Tab`, `Escape`, arrows, etc.).
    pub async fn press_key(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
        key: &str,
    ) -> Result<BrowserActionVerification, BrowserError> {
        let canonical = match key.trim() {
            "Enter" | "enter" => "Enter",
            "Tab" | "tab" => "Tab",
            "Escape" | "escape" | "Esc" => "Escape",
            "Backspace" | "backspace" => "Backspace",
            "ArrowDown" | "Down" => "ArrowDown",
            "ArrowUp" | "Up" => "ArrowUp",
            "PageDown" => "PageDown",
            "PageUp" => "PageUp",
            other => {
                return Err(BrowserError::VerificationFailed(format!(
                    "Unsupported browser key '{other}'."
                )))
            }
        };
        let (_tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        conn.send(
            "Input.dispatchKeyEvent",
            json!({ "type": "keyDown", "key": canonical }),
            Duration::from_secs(4),
        )
        .await?;
        conn.send(
            "Input.dispatchKeyEvent",
            json!({ "type": "keyUp", "key": canonical }),
            Duration::from_secs(4),
        )
        .await?;
        let post = self
            .eval_value(
                &conn,
                "({ url: location.href, title: document.title || '' })",
                Duration::from_secs(3),
            )
            .await
            .unwrap_or_else(|_| json!({}));
        Ok(BrowserActionVerification {
            verified: true,
            action: "browser.press_key".to_string(),
            detail: format!("Dispatched key '{canonical}'"),
            current_url: post
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            page_title: post
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
        })
    }

    /// Capture a PNG screenshot of the tab surface and retain at most `MAX_RETAINED_SCREENSHOTS` per session.
    pub async fn capture_screenshot(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
    ) -> Result<PathBuf, BrowserError> {
        let (_tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let res = conn
            .send(
                "Page.captureScreenshot",
                json!({ "format": "png", "fromSurface": true }),
                Duration::from_secs(10),
            )
            .await?;
        let b64 = res
            .get("data")
            .and_then(|v| v.as_str())
            .ok_or_else(|| BrowserError::CdpError("Screenshot data missing".into()))?;
        let png = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| BrowserError::CdpError(format!("Base64 screenshot decode failed: {e}")))?;

        let path = self.screenshots_dir.join(format!(
            "browser_{}_{}.png",
            session_id,
            Utc::now().format("%Y%m%d_%H%M%S_%3f")
        ));
        fs::write(&path, &png)?;

        // Bound retained screenshots to preserve disk and memory.
        if let Some(rt) = self.sessions.get(session_id) {
            let mut shots = rt.screenshots.lock();
            shots.push(path.clone());
            while shots.len() > MAX_RETAINED_SCREENSHOTS {
                let oldest = shots.remove(0);
                let _ = fs::remove_file(oldest);
            }
        }
        Ok(path)
    }

    /// Download a remote file into the session's sandboxed downloads directory using `download_safely`.
    pub async fn download_file(
        &self,
        session_id: &str,
        raw_url: &str,
        suggested_filename: Option<&str>,
    ) -> Result<DownloadOutcome, BrowserError> {
        let policy = self.session_policy(session_id)?;
        let dir = self.data_dir.join("downloads").join(session_id);
        let outcome = download_safely(
            raw_url,
            suggested_filename,
            &dir,
            &policy,
            DEFAULT_MAX_DOWNLOAD_BYTES,
            Some(&self.audit),
        )
        .await?;
        self.log_browser_audit(
            "BROWSER_DOWNLOAD_COMPLETED",
            session_id,
            None,
            "MEDIUM",
            "SUCCESS",
            json!({ "filename": outcome.filename, "bytes": outcome.bytes_written, "sha256": outcome.sha256 }),
        );
        Ok(outcome)
    }

    /// Validate a local file against the active tab's destination URL prior to upload approval.
    pub async fn prepare_upload(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
        local_file_path: &Path,
    ) -> Result<UploadApprovalSummary, BrowserError> {
        let policy = self.session_policy(session_id)?;
        let (_tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let url_val = self
            .eval_value(&conn, "location.href", Duration::from_secs(3))
            .await?;
        let current_url = url_val.as_str().unwrap_or("about:blank");
        validate_upload_target(local_file_path, current_url, &policy, Some(&self.audit))
    }

    /// Attach a pre-validated local file to a `<input type="file">` element via `DOM.setFileInputFiles`.
    pub async fn upload_file(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
        selector: &str,
        local_file_path: &Path,
    ) -> Result<UploadApprovalSummary, BrowserError> {
        let summary = self
            .prepare_upload(session_id, tab_id, local_file_path)
            .await?;
        let (_tid, conn) = self.get_or_connect_tab(session_id, tab_id).await?;
        let doc = conn
            .send(
                "DOM.getDocument",
                json!({ "depth": -1 }),
                Duration::from_secs(5),
            )
            .await?;
        let root_id = doc
            .pointer("/root/nodeId")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| BrowserError::CdpError("Missing DOM root nodeId".into()))?;
        let q = conn
            .send(
                "DOM.querySelector",
                json!({ "nodeId": root_id, "selector": selector }),
                Duration::from_secs(5),
            )
            .await?;
        let node_id = q.get("nodeId").and_then(|v| v.as_i64()).unwrap_or(0);
        if node_id <= 0 {
            return Err(BrowserError::VerificationFailed(format!(
                "File input '{selector}' not found on page."
            )));
        }
        conn.send(
            "DOM.setFileInputFiles",
            json!({
                "nodeId": node_id,
                "files": [summary.local_file_path.to_string_lossy()]
            }),
            Duration::from_secs(5),
        )
        .await?;
        self.log_browser_audit(
            "BROWSER_FILE_UPLOAD_ATTACHED",
            session_id,
            None,
            "HIGH",
            "SUCCESS",
            json!({ "domain": summary.destination_domain, "file": summary.filename, "sha256": summary.sha256 }),
        );
        Ok(summary)
    }

    /// Close a browser session, terminate its child process, release screenshots, and optionally purge profile data.
    pub fn close_session(
        &self,
        session_id: &str,
        clear_profile_data: bool,
    ) -> Result<(), BrowserError> {
        let rt = self
            .sessions
            .get(session_id)
            .ok_or_else(|| BrowserError::SessionNotFound(session_id.to_string()))?
            .clone();

        self.browser_ws.remove(session_id);
        let tab_keys: Vec<String> = self
            .tab_ws
            .iter()
            .filter(|e| e.key().starts_with(&format!("{session_id}:")))
            .map(|e| e.key().clone())
            .collect();
        for k in tab_keys {
            self.tab_ws.remove(&k);
        }

        if let Some(mut child) = rt.child.lock().take() {
            let _ = child.kill();
            let _ = child.wait();
        }

        let (is_persistent, profile_dir) = {
            let guard = rt.info.read();
            (guard.is_persistent, guard.profile_dir.clone())
        };
        if clear_profile_data && !is_persistent {
            let _ = fs::remove_dir_all(&profile_dir);
        }
        for shot in rt.screenshots.lock().drain(..) {
            let _ = fs::remove_file(shot);
        }

        self.sessions.remove(session_id);
        self.log_browser_audit(
            "BROWSER_SESSION_CLOSED",
            session_id,
            None,
            "LOW",
            "SUCCESS",
            json!({ "cleared_profile": clear_profile_data }),
        );
        Ok(())
    }

    /// Recover cleanly if a browser process crashed ONLY when no non-idempotent form/transfer action is in flight.
    pub async fn recover_session(
        &self,
        session_id: &str,
    ) -> Result<BrowserSessionInfo, BrowserError> {
        let (opts, unsafe_in_flight) = {
            let rt = self
                .sessions
                .get(session_id)
                .ok_or_else(|| BrowserError::SessionNotFound(session_id.to_string()))?;
            (
                rt.options.clone(),
                rt.in_flight_non_idempotent.load(Ordering::Acquire),
            )
        };
        if unsafe_in_flight {
            self.log_browser_audit(
                "BROWSER_RECOVERY_BLOCKED_UNSAFE",
                session_id,
                None,
                "HIGH",
                "BLOCKED",
                json!({ "reason": "non-idempotent action was in flight before crash" }),
            );
            return Err(BrowserError::ProcessCrashed(format!(
                "Session '{session_id}' crashed during a non-idempotent action; manual confirmation required before retry"
            )));
        }
        let _ = self.close_session(session_id, false);
        self.launch_session(opts).await
    }

    /// Mark whether a non-idempotent action (e.g., form submit/payment/upload) is currently in flight.
    pub fn set_non_idempotent_in_flight(&self, session_id: &str, active: bool) {
        if let Some(rt) = self.sessions.get(session_id) {
            rt.in_flight_non_idempotent.store(active, Ordering::Release);
        }
    }

    /// Audit all tracked sessions and identify crashed processes and unsafe-to-auto-recover sessions.
    pub fn reconcile_sessions(&self) -> BrowserRecoveryReport {
        self.refresh_all_process_states();
        let mut active_sessions = 0usize;
        let mut crashed_sessions = Vec::new();
        let mut skipped_unsafe_recovery = Vec::new();
        for entry in self.sessions.iter() {
            let info = entry.value().info.read().clone();
            match info.state {
                SessionState::Active => active_sessions += 1,
                SessionState::Crashed => {
                    crashed_sessions.push(info.session_id.clone());
                    if entry
                        .value()
                        .in_flight_non_idempotent
                        .load(Ordering::Acquire)
                    {
                        skipped_unsafe_recovery.push(info.session_id);
                    }
                }
                SessionState::Closed => {}
            }
        }
        BrowserRecoveryReport {
            active_sessions,
            crashed_sessions,
            skipped_unsafe_recovery,
        }
    }

    /// Terminate and purge all active and crashed browser sessions (called on shutdown/Drop).
    pub fn close_all_sessions(&self) {
        let ids: Vec<String> = self.sessions.iter().map(|e| e.key().clone()).collect();
        for id in ids {
            let _ = self.close_session(&id, true);
        }
    }

    pub fn active_session_count(&self) -> usize {
        self.sessions.len()
    }

    /// Prune stale PNG screenshots in `screenshots_dir` beyond `max_retained` to bound disk usage.
    pub fn prune_idle_screenshots(&self, max_retained: usize) -> usize {
        let cap = max_retained.max(1);
        let Ok(entries) = fs::read_dir(&self.screenshots_dir) else {
            return 0;
        };
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let is_png = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
                if !is_png || !path.is_file() {
                    return None;
                }
                let modified = e
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(std::time::UNIX_EPOCH);
                Some((modified, path))
            })
            .collect();
        if files.len() <= cap {
            return 0;
        }
        files.sort_by_key(|a| a.0);
        let to_remove = files.len().saturating_sub(cap);
        let mut removed = 0usize;
        for (_, path) in files.into_iter().take(to_remove) {
            if fs::remove_file(path).is_ok() {
                removed += 1;
            }
        }
        removed
    }

    fn refresh_all_process_states(&self) {
        let ids: Vec<String> = self.sessions.iter().map(|e| e.key().clone()).collect();
        for id in ids {
            let _ = self.refresh_process_state(&id);
        }
    }

    fn refresh_process_state(&self, session_id: &str) -> Result<(), BrowserError> {
        let entry = self
            .sessions
            .get(session_id)
            .ok_or_else(|| BrowserError::SessionNotFound(session_id.to_string()))?;
        let exited = {
            let mut guard = entry.child.lock();
            if let Some(ref mut child) = *guard {
                matches!(child.try_wait(), Ok(Some(_)))
            } else {
                true
            }
        };
        if exited {
            entry.info.write().state = SessionState::Crashed;
        }
        Ok(())
    }

    fn set_active_tab_id(&self, session_id: &str, tab_id: &str, url: Option<&str>) {
        if let Some(entry) = self.sessions.get(session_id) {
            let mut info = entry.info.write();
            info.active_tab_id = Some(tab_id.to_string());
            if let Some(u) = url {
                info.current_url = Some(sanitize_url_for_audit(u));
            }
        }
    }

    fn session_policy(&self, session_id: &str) -> Result<BrowserNetworkPolicy, BrowserError> {
        let info = self.get_session_info(session_id)?;
        if info.state != SessionState::Active {
            return Err(BrowserError::ProcessCrashed(session_id.to_string()));
        }
        let rt = self
            .sessions
            .get(session_id)
            .ok_or_else(|| BrowserError::SessionNotFound(session_id.to_string()))?;
        Ok(rt.options.network_policy.clone())
    }

    // Reuse cached page WebSocket or attach a new guarded CdpConnection with Document Fetch interception.
    async fn get_or_connect_tab(
        &self,
        session_id: &str,
        tab_id: Option<&str>,
    ) -> Result<(String, Arc<CdpConnection>), BrowserError> {
        let info = self.get_session_info(session_id)?;
        if info.state != SessionState::Active {
            return Err(BrowserError::ProcessCrashed(session_id.to_string()));
        }
        let target_id = tab_id
            .map(ToOwned::to_owned)
            .or_else(|| info.active_tab_id.clone())
            .ok_or_else(|| BrowserError::TabNotFound("no active tab".to_string()))?;

        let key = format!("{session_id}:{target_id}");
        if let Some(existing) = self.tab_ws.get(&key) {
            return Ok((target_id, existing.clone()));
        }

        let targets = fetch_page_targets(info.debug_port).await?;
        let target = targets
            .into_iter()
            .find(|t| t.id == target_id)
            .ok_or_else(|| BrowserError::TabNotFound(target_id.clone()))?;
        let ws = target.ws_url.unwrap_or_else(|| {
            format!(
                "ws://127.0.0.1:{}/devtools/page/{target_id}",
                info.debug_port
            )
        });
        let policy = self.session_policy(session_id)?;
        let conn = Arc::new(
            CdpConnection::connect_with_guard(&ws, Some((policy, Arc::clone(&self.audit)))).await?,
        );
        let _ = conn
            .send(
                "Fetch.enable",
                json!({ "patterns": [{ "resourceType": "Document", "requestStage": "Request" }] }),
                Duration::from_secs(3),
            )
            .await;
        self.tab_ws.insert(key, Arc::clone(&conn));
        Ok((target_id, conn))
    }

    // Poll `document.readyState` until interactive/complete or `max_wait` elapses.
    async fn wait_for_ready(&self, conn: &CdpConnection, max_wait: Duration) {
        let deadline = std::time::Instant::now() + max_wait;
        while std::time::Instant::now() < deadline {
            if let Ok(v) = self
                .eval_value(conn, "document.readyState", Duration::from_secs(2))
                .await
            {
                if matches!(v.as_str(), Some("interactive" | "complete")) {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    }

    async fn eval_value(
        &self,
        conn: &CdpConnection,
        expr: &str,
        timeout: Duration,
    ) -> Result<Value, BrowserError> {
        let res = conn
            .send(
                "Runtime.evaluate",
                json!({
                    "expression": expr,
                    "returnByValue": true,
                    "awaitPromise": true,
                }),
                timeout,
            )
            .await?;
        if let Some(ex) = res.get("exceptionDetails") {
            return Err(BrowserError::CdpError(format!("JS exception: {ex}")));
        }
        Ok(res.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    fn log_browser_audit(
        &self,
        event_type: &str,
        session_id: &str,
        tool_name: Option<&str>,
        risk_level: &str,
        status: &str,
        val: Value,
    ) {
        let mut details = BTreeMap::new();
        details.insert("details".to_string(), val);
        self.audit.log_event(AuditEventInput {
            event_type,
            actor: "browser_manager",
            session_id,
            request_id: None,
            tool_name,
            arguments: None,
            risk_level: Some(risk_level),
            approval_id: None,
            status,
            details,
        });
    }
}

impl Drop for BrowserManager {
    fn drop(&mut self) {
        self.close_all_sessions();
    }
}

fn headless_flag(sessions: &DashMap<String, Arc<SessionRuntime>>, id: &str) -> bool {
    sessions.get(id).is_some_and(|e| e.options.headless)
}

// Ephemeral port bind on loopback; port is immediately released for Chromium's debug server.
fn allocate_free_loopback_port() -> Result<u16, BrowserError> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

fn sanitize_profile_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    if cleaned.is_empty() {
        "default_profile".to_string()
    } else {
        cleaned
    }
}

fn parse_elements(val: Option<&Value>) -> Vec<InteractiveElementInfo> {
    val.and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| serde_json::from_value::<InteractiveElementInfo>(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}
