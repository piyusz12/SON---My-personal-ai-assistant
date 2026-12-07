//! Error definitions for `son-browser`.
//!
//! # Role in SON
//! Centralizes typed failure modes across browser discovery, CDP WebSocket transport, SSRF/network
//! policy enforcement, post-action DOM verification, CAPTCHA/MFA human-handoff gates, and guarded
//! file transfers.
//!
//! # Invariants
//! Security denials (`PolicyBlocked`, `RedirectBlocked`, `DownloadRejected`, `UploadRejected`) and
//! human-in-the-loop gates (`CaptchaOrMfaRequired`) are distinct variants so callers and the agent
//! runtime never mistake a policy block or MFA challenge for a transient transport error.

use thiserror::Error;

/// Unified error type for SON V4.1 Browser Automation Engine (`son-browser`).
#[derive(Debug, Error)]
pub enum BrowserError {
    /// No supported Chromium executable was found at standard Windows install paths.
    #[error("No supported Chromium browser (Chrome, Edge, Brave) was detected on this system.")]
    NoBrowserInstalled,

    /// Navigation or transfer URL violated `BrowserNetworkPolicy` (scheme, IP, allow/denylist, or DNS).
    #[error("Browser security policy blocked navigation to '{url}': {reason}")]
    PolicyBlocked { url: String, reason: String },

    /// An HTTP or client-side redirect violated SSRF or same-site redirect rules.
    #[error("Redirect blocked from '{from}' to '{to}': {reason}")]
    RedirectBlocked {
        from: String,
        to: String,
        reason: String,
    },

    /// Requested session ID does not exist in `BrowserManager`.
    #[error("Browser session '{0}' was not found.")]
    SessionNotFound(String),

    /// Active concurrent isolated browser sessions hit `MAX_BROWSER_SESSIONS`.
    #[error("Browser session limit reached (max {0} concurrent isolated sessions).")]
    SessionLimitReached(usize),

    /// Requested CDP page target ID does not exist or has no active tab.
    #[error("Browser tab '{0}' was not found.")]
    TabNotFound(String),

    /// Child Chromium process exited unexpectedly or crashed during a non-idempotent action.
    #[error("Browser process for session '{0}' terminated unexpectedly.")]
    ProcessCrashed(String),

    /// Transport, serialization, or remote protocol error from Chrome DevTools.
    #[error("Chrome DevTools Protocol error: {0}")]
    CdpError(String),

    /// Operation exceeded its configured timeout budget.
    #[error("Browser operation '{0}' timed out after {1:.1}s.")]
    Timeout(String, f64),

    /// DOM post-action check failed (e.g., missing selector, readback mismatch, empty history).
    #[error("Post-action verification failed: {0}")]
    VerificationFailed(String),

    /// Download violated size, redirect, path-traversal, or executable-artifact policy.
    #[error("Download rejected: {0}")]
    DownloadRejected(String),

    /// Upload target failed validation or pointed to a sensitive/system path.
    #[error("Upload rejected: {0}")]
    UploadRejected(String),

    /// Page presented a CAPTCHA or MFA prompt; automation pauses for user takeover.
    #[error("CAPTCHA or MFA challenge detected ({0}); handing control back to the user.")]
    CaptchaOrMfaRequired(String),

    /// Underlying filesystem or process I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
