//! SON V4.1 Native Rust Browser Automation & Web Threat Protection (`son-browser`).

pub mod cdp;
pub mod discovery;
pub mod error;
pub mod manager;
pub mod policy;
pub mod transfers;

pub use cdp::{fetch_browser_ws_url, fetch_page_targets, CdpConnection, CdpTargetInfo};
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
