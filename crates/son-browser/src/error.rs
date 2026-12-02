use thiserror::Error;

/// Unified error type for SON V4.1 Browser Automation Engine (`son-browser`).
#[derive(Debug, Error)]
pub enum BrowserError {
    #[error("No supported Chromium browser (Chrome, Edge, Brave) was detected on this system.")]
    NoBrowserInstalled,

    #[error("Browser security policy blocked navigation to '{url}': {reason}")]
    PolicyBlocked { url: String, reason: String },

    #[error("Redirect blocked from '{from}' to '{to}': {reason}")]
    RedirectBlocked {
        from: String,
        to: String,
        reason: String,
    },

    #[error("Browser session '{0}' was not found.")]
    SessionNotFound(String),

    #[error("Browser session limit reached (max {0} concurrent isolated sessions).")]
    SessionLimitReached(usize),

    #[error("Browser tab '{0}' was not found.")]
    TabNotFound(String),

    #[error("Browser process for session '{0}' terminated unexpectedly.")]
    ProcessCrashed(String),

    #[error("Chrome DevTools Protocol error: {0}")]
    CdpError(String),

    #[error("Browser operation '{0}' timed out after {1:.1}s.")]
    Timeout(String, f64),

    #[error("Post-action verification failed: {0}")]
    VerificationFailed(String),

    #[error("Download rejected: {0}")]
    DownloadRejected(String),

    #[error("Upload rejected: {0}")]
    UploadRejected(String),

    #[error("CAPTCHA or MFA challenge detected ({0}); handing control back to the user.")]
    CaptchaOrMfaRequired(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
