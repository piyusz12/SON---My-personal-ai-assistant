//! Chromium binary discovery on Windows hosts.
//!
//! # Role in SON
//! Locates installed Chromium-family executables (`chrome.exe`, `msedge.exe`, `brave.exe`) on the
//! host so `BrowserManager` can launch isolated CDP sessions without bundling a browser binary.
//!
//! # Data Flow & Invariants
//! - Probes standard `ProgramFiles`, `ProgramFiles(x86)`, and `LOCALAPPDATA` installation paths
//!   and verifies `Path::is_file()` before reporting a candidate.
//! - Read-only and stateless; never modifies the filesystem or reads user browser profiles.

use serde::{Deserialize, Serialize};
use std::env;
use std::path::{Path, PathBuf};

/// Supported Chromium-based browser engines that expose CDP over `--remote-debugging-port`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserKind {
    Chrome,
    Edge,
    Brave,
}

impl BrowserKind {
    /// Canonical lowercase identifier used in audit logs and session metadata.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Edge => "edge",
            Self::Brave => "brave",
        }
    }
}

/// Verified local browser installation discovered on disk.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstalledBrowser {
    pub kind: BrowserKind,
    pub display_name: String,
    pub executable_path: PathBuf,
}

/// Detect actually installed Chromium-based browsers on Windows without assuming paths exist.
pub fn detect_installed_browsers() -> Vec<InstalledBrowser> {
    let mut found = Vec::new();
    let local_app = env::var("LOCALAPPDATA").unwrap_or_default();
    let pf = env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
    let pf_x86 =
        env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".to_string());

    // Probe in preference order per browser (system-wide installs before per-user LocalAppData).
    let candidates: &[(BrowserKind, &str, Vec<PathBuf>)] = &[
        (
            BrowserKind::Chrome,
            "Google Chrome",
            vec![
                Path::new(&pf).join(r"Google\Chrome\Application\chrome.exe"),
                Path::new(&pf_x86).join(r"Google\Chrome\Application\chrome.exe"),
                Path::new(&local_app).join(r"Google\Chrome\Application\chrome.exe"),
            ],
        ),
        (
            BrowserKind::Edge,
            "Microsoft Edge",
            vec![
                Path::new(&pf_x86).join(r"Microsoft\Edge\Application\msedge.exe"),
                Path::new(&pf).join(r"Microsoft\Edge\Application\msedge.exe"),
            ],
        ),
        (
            BrowserKind::Brave,
            "Brave Browser",
            vec![
                Path::new(&pf).join(r"BraveSoftware\Brave-Browser\Application\brave.exe"),
                Path::new(&local_app).join(r"BraveSoftware\Brave-Browser\Application\brave.exe"),
            ],
        ),
    ];

    for (kind, name, paths) in candidates {
        for p in paths {
            // Skip empty env expansions (e.g., if LOCALAPPDATA is unset) and take first existing binary.
            if !p.as_os_str().is_empty() && p.is_file() {
                found.push(InstalledBrowser {
                    kind: *kind,
                    display_name: (*name).to_string(),
                    executable_path: p.clone(),
                });
                break;
            }
        }
    }

    found
}

/// Select the requested browser kind if installed, otherwise fall back to the first detected browser.
pub fn select_preferred_browser(preferred: Option<BrowserKind>) -> Option<InstalledBrowser> {
    let all = detect_installed_browsers();
    if let Some(kind) = preferred {
        if let Some(m) = all.iter().find(|b| b.kind == kind) {
            return Some(m.clone());
        }
    }
    all.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_discovery_never_panics_and_returns_existing_paths() {
        let browsers = detect_installed_browsers();
        for b in browsers {
            assert!(b.executable_path.is_file());
        }
    }
}
