//! SON V4.1 Native Rust Browser Automation & Web Threat Protection (`son-browser`).
//!
//! # Role in SON
//! `son-browser` provides isolated, policy-enforced Chromium automation over the Chrome DevTools
//! Protocol (CDP). It powers agent web browsing, page observation, form interaction, and guarded
//! file transfers without ever importing the user's personal browser profile or extensions.
//!
//! # Data Flow
//! 1. `discovery` locates an installed Chromium binary (`Chrome`, `Edge`, or `Brave`).
//! 2. `manager::BrowserManager` spawns the browser in an isolated `--user-data-dir` on a loopback
//!    debug port and connects over WebSocket via `cdp::CdpConnection`.
//! 3. `policy::BrowserNetworkPolicy` validates initial URLs, DNS resolutions, and every `Fetch.requestPaused`
//!    document redirect hop to prevent SSRF, DNS rebinding, and cross-domain hijacking.
//! 4. `manager` wraps observed DOM text through `son_security::wrap_untrusted_content` and checks
//!    for CAPTCHA/MFA challenges before returning `PageObservation` to the caller.
//! 5. `transfers` handles sandboxed downloads (magic-byte/extension blocking, SHA-256, optional
//!    Defender scan) and explicit upload preflight checks.
//!
//! # Security & Concurrency Invariants
//! - Sessions and tabs are capped (`MAX_BROWSER_SESSIONS`, `MAX_TABS_PER_SESSION`) and tracked
//!   in concurrent `DashMap`s; `BrowserManager::drop` tears down all spawned processes.
//! - Private, loopback, link-local, and cloud IMDS IPs are blocked fail-closed unless a narrow
//!   `host:port` local dev origin is explicitly allowlisted.
//! - Downloaded artifacts are never auto-executed, and crash recovery refuses to auto-retry when a
//!   non-idempotent action was in flight.

pub mod cdp;
pub mod credentials;
pub mod discovery;
pub mod error;
pub mod manager;
pub mod policy;
pub mod transfers;

pub use cdp::{fetch_browser_ws_url, fetch_page_targets, CdpConnection, CdpTargetInfo};
pub use credentials::{
    BrowserCredentialBinding, BrowserCredentialBroker, PersistentBrowserProfileRecord,
    PersistentProfileRegistry,
};
pub use discovery::{
    detect_installed_browsers, select_preferred_browser, BrowserKind, InstalledBrowser,
};
pub use error::BrowserError;
pub use manager::{
    BrowserActionVerification, BrowserManager, BrowserRecoveryReport, BrowserSessionInfo,
    BrowserTabInfo, InteractiveElementInfo, LaunchSessionOptions, PageObservation, SessionState,
    MAX_BROWSER_SESSIONS, MAX_DOM_TEXT_CHARS, MAX_RETAINED_SCREENSHOTS, MAX_TABS_PER_SESSION,
};
pub use policy::{
    detect_captcha_or_mfa_indicators, is_forbidden_ip, sanitize_url_for_audit,
    BrowserNetworkPolicy, ValidatedNavigationTarget,
};
pub use transfers::{
    allocate_unique_path, download_safely, sanitize_filename, validate_upload_target,
    DownloadOutcome, UploadApprovalSummary, DEFAULT_MAX_DOWNLOAD_BYTES,
};
