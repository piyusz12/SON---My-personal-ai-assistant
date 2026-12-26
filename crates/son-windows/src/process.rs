//! Allowlisted Windows application launcher, URI opener, and process lifecycle manager.
//!
//! Bridges SON to `sysinfo` for process enumeration and termination while
//! enforcing an explicit executable/URI allowlist (`NativeProcessManager`) and
//! protecting critical Windows OS processes (`csrss.exe`, `lsass.exe`, etc.).

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::process::Command;
use std::sync::LazyLock;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, System};
use thiserror::Error;

static SHARED_PROC_SYS: LazyLock<Mutex<Option<System>>> = LazyLock::new(|| Mutex::new(None));

// Keep a persistent `sysinfo::System` instance so repeated process queries reuse OS handles
// and produce accurate inter-poll CPU usage percentages.
fn with_process_snapshot<T>(
    refresh_kind: ProcessRefreshKind,
    f: impl FnOnce(&System) -> T,
) -> Option<T> {
    let mut guard = SHARED_PROC_SYS.lock();
    if guard.is_none() {
        *guard = System::new().ok();
    }
    let sys = guard.as_mut()?;
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind);
    Some(f(sys))
}

/// Errors from unapproved application names, protected OS processes, or spawning failures.
#[derive(Debug, Error)]
pub enum ProcessError {
    #[error("Security Error: Application '{0}' is not in the approved executable allowlist.")]
    UnapprovedApplication(String),

    #[error("Security Error: Refusing to terminate critical OS process '{0}'.")]
    CriticalProcessProtected(String),

    #[error("Process launch failed: {0}")]
    LaunchFailed(String),
}

/// Allowlisted application or Windows URI scheme entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecutableEntry {
    pub key: String,
    pub binary: String,
    pub is_uri: bool,
    pub description: String,
}

/// Snapshot of a running Windows process's PID, name, CPU, and RSS memory.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub cpu_usage: f32,
    pub memory_mb: f64,
}

// System/session/desktop processes that must never be terminated by automation.
const CRITICAL_PROCESSES: &[&str] = &[
    "system",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "services.exe",
    "lsass.exe",
    "svchost.exe",
    "dwm.exe",
    "winlogon.exe",
    "explorer.exe",
];

/// Approved executable registry & safe Windows process manager.
#[derive(Debug)]
pub struct NativeProcessManager {
    allowlist: HashMap<String, ExecutableEntry>,
}

impl Default for NativeProcessManager {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeProcessManager {
    pub fn new() -> Self {
        let mut map = HashMap::new();
        let entries = [
            ("vscode", "code", false, "Visual Studio Code"),
            ("vs code", "code", false, "Visual Studio Code"),
            ("visual studio code", "code", false, "Visual Studio Code"),
            ("code", "code", false, "Visual Studio Code CLI"),
            (
                "chrome",
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                false,
                "Google Chrome",
            ),
            (
                "google chrome",
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                false,
                "Google Chrome",
            ),
            (
                "firefox",
                r"C:\Program Files\Mozilla Firefox\firefox.exe",
                false,
                "Mozilla Firefox",
            ),
            (
                "edge",
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                false,
                "Microsoft Edge",
            ),
            (
                "msedge",
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                false,
                "Microsoft Edge",
            ),
            ("notepad", "notepad.exe", false, "Windows Notepad"),
            ("explorer", "explorer.exe", false, "Windows File Explorer"),
            (
                "file explorer",
                "explorer.exe",
                false,
                "Windows File Explorer",
            ),
            ("calculator", "calc.exe", false, "Windows Calculator"),
            ("calc", "calc.exe", false, "Windows Calculator"),
            ("terminal", "wt.exe", false, "Windows Terminal"),
            ("windows terminal", "wt.exe", false, "Windows Terminal"),
            ("paint", "mspaint.exe", false, "Microsoft Paint"),
            ("snipping tool", "snippingtool.exe", false, "Snipping Tool"),
            ("task manager", "taskmgr.exe", false, "Windows Task Manager"),
            ("word", "winword.exe", false, "Microsoft Word"),
            ("excel", "excel.exe", false, "Microsoft Excel"),
            ("powerpoint", "powerpnt.exe", false, "Microsoft PowerPoint"),
            ("git", "git", false, "Git CLI"),
            ("docker", "docker", false, "Docker CLI"),
            ("python", "python", false, "Python Interpreter"),
            ("powershell", "powershell.exe", false, "Windows PowerShell"),
            ("spotify", "spotify:", true, "Spotify Desktop"),
            ("settings", "ms-settings:", true, "Windows Settings"),
        ];
        for (key, bin, is_uri, desc) in entries {
            map.insert(
                key.to_string(),
                ExecutableEntry {
                    key: key.to_string(),
                    binary: bin.to_string(),
                    is_uri,
                    description: desc.to_string(),
                },
            );
        }
        // Dynamically register common per-user browser installs (e.g., Opera / Opera GX)
        // when present under `%LOCALAPPDATA%\Programs` or `%ProgramFiles%` even without a Start Menu `.lnk`.
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let local_p = std::path::PathBuf::from(local);
            let opera_candidates: &[(&[&str], std::path::PathBuf, &str)] = &[
                (
                    &["opera", "opera browser"],
                    local_p.join(r"Programs\Opera\opera.exe"),
                    "Opera Browser",
                ),
                (
                    &["opera gx", "operagx"],
                    local_p.join(r"Programs\Opera GX\opera.exe"),
                    "Opera GX Browser",
                ),
            ];
            for (aliases, path, desc) in opera_candidates {
                if path.is_file() {
                    let bin = path.to_string_lossy().into_owned();
                    for alias in *aliases {
                        map.entry((*alias).to_string()).or_insert_with(|| ExecutableEntry {
                            key: (*alias).to_string(),
                            binary: bin.clone(),
                            is_uri: false,
                            description: desc.to_string(),
                        });
                    }
                }
            }
        }
        // Merge dynamically discovered Start Menu `.lnk` applications (`Programs`) without
        // overriding curated built-in aliases or allowing script/admin hosts.
        for app in crate::app_discovery::discover_start_menu_apps() {
            map.entry(app.key.clone()).or_insert(app);
        }
        Self { allowlist: map }
    }

    /// Look up an allowlisted or installed Start Menu application alias case-insensitively.
    pub fn resolve(&self, name: &str) -> Option<&ExecutableEntry> {
        let norm = crate::app_discovery::normalize_app_key(name);
        if norm.is_empty() {
            return None;
        }
        if let Some(exact) = self.allowlist.get(&norm) {
            return Some(exact);
        }
        if norm.len() >= 3 {
            let matches: Vec<&ExecutableEntry> = self
                .allowlist
                .iter()
                .filter(|(k, _)| k.starts_with(&norm) || k.split_whitespace().any(|w| w == norm))
                .map(|(_, v)| v)
                .collect();
            if matches.len() == 1 {
                return Some(matches[0]);
            }
        }
        None
    }

    /// Return all allowlisted executable and URI entries sorted by key.
    pub fn list_approved(&self) -> Vec<ExecutableEntry> {
        let mut v: Vec<_> = self.allowlist.values().cloned().collect();
        v.sort_by(|a, b| a.key.cmp(&b.key));
        v
    }

    /// List running OS processes sorted by memory usage descending, capped at `limit`.
    pub fn list_processes(limit: usize) -> Vec<ProcessInfo> {
        let refresh = ProcessRefreshKind::nothing().with_cpu().with_memory();
        with_process_snapshot(refresh, |sys| {
            let mut list: Vec<ProcessInfo> = sys
                .processes()
                .iter()
                .map(|(pid, proc_)| ProcessInfo {
                    pid: pid.as_u32(),
                    name: proc_.name().to_string_lossy().into_owned(),
                    cpu_usage: proc_.cpu_usage(),
                    memory_mb: proc_.memory() as f64 / (1024.0 * 1024.0),
                })
                .collect();
            list.sort_by(|a, b| {
                b.memory_mb
                    .total_cmp(&a.memory_mb)
                    .then_with(|| a.pid.cmp(&b.pid))
            });
            list.truncate(limit);
            list
        })
        .unwrap_or_default()
    }

    /// Check whether any running process name contains `name` (case-insensitive).
    pub fn is_app_running(name: &str) -> bool {
        let needle = name.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return false;
        }
        with_process_snapshot(ProcessRefreshKind::nothing(), |sys| {
            sys.processes().values().any(|p| {
                p.name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .contains(&needle)
            })
        })
        .unwrap_or(false)
    }

    /// Launch an allowlisted desktop application safely (`shell=False`, no interpolation).
    pub fn launch_application(&self, name: &str, args: &[String]) -> Result<u32, ProcessError> {
        let entry = self
            .resolve(name)
            .ok_or_else(|| ProcessError::UnapprovedApplication(name.to_string()))?;

        if entry.is_uri {
            Self::open_approved_url(&entry.binary)?;
            return Ok(0);
        }

        let child = Command::new(&entry.binary)
            .args(args)
            .spawn()
            .map_err(|e| ProcessError::LaunchFailed(format!("{}: {e}", entry.binary)))?;
        Ok(child.id())
    }

    /// Safely open a validated `https://` URL or allowlisted Windows URI (`ms-settings:`, `spotify:`).
    pub fn open_approved_url(target: &str) -> Result<(), ProcessError> {
        let clean = target.trim();
        let allowed = clean.starts_with("https://")
            || clean.starts_with("http://")
            || clean == "spotify:"
            || clean == "ms-settings:";
        if !allowed {
            return Err(ProcessError::UnapprovedApplication(clean.to_string()));
        }

        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let file: Vec<u16> = format!("{clean}\0").encode_utf16().collect();
        // SAFETY: `op` and `file` are null-terminated UTF-16 buffers valid for the call duration.
        let hinst = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(op.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // Win32 `ShellExecuteW` returns an `HINSTANCE` value > 32 on success; <= 32 is an error code.
        if (hinst.0 as isize) <= 32 {
            return Err(ProcessError::LaunchFailed(format!(
                "ShellExecuteW failed with code {}",
                hinst.0 as isize
            )));
        }
        Ok(())
    }

    /// Terminate matching non-critical processes (graceful `SIGTERM` first unless `force` is true).
    pub fn close_application(name: &str, force: bool) -> Result<usize, ProcessError> {
        let needle = name.trim().to_ascii_lowercase();
        // Reject protected OS processes both before scanning and per matched process entry.
        if CRITICAL_PROCESSES
            .iter()
            .any(|crit| needle == *crit || format!("{needle}.exe") == *crit)
        {
            return Err(ProcessError::CriticalProcessProtected(name.to_string()));
        }

        let needle_exe = format!("{needle}.exe");
        with_process_snapshot(ProcessRefreshKind::nothing(), |sys| {
            let mut terminated = 0usize;
            for proc_ in sys.processes().values() {
                let pname = proc_.name().to_string_lossy().to_ascii_lowercase();
                if pname == needle || pname == needle_exe {
                    if CRITICAL_PROCESSES.contains(&pname.as_str()) {
                        return Err(ProcessError::CriticalProcessProtected(pname));
                    }
                    if force {
                        if proc_.kill() {
                            terminated += 1;
                        }
                    } else if proc_.kill_with(Signal::Term).unwrap_or(false) || proc_.kill() {
                        terminated += 1;
                    }
                }
            }
            Ok(terminated)
        })
        .ok_or_else(|| ProcessError::LaunchFailed("sysinfo init failed".to_string()))?
    }

    /// Terminate a specific non-critical process by `pid`.
    pub fn kill_pid(pid: u32) -> Result<bool, ProcessError> {
        with_process_snapshot(ProcessRefreshKind::nothing(), |sys| {
            if let Some(p) = sys.process(Pid::from_u32(pid)) {
                let pname = p.name().to_string_lossy().to_ascii_lowercase();
                if CRITICAL_PROCESSES.contains(&pname.as_str()) {
                    return Err(ProcessError::CriticalProcessProtected(pname));
                }
                return Ok(p.kill());
            }
            Ok(false)
        })
        .ok_or_else(|| ProcessError::LaunchFailed("sysinfo init failed".to_string()))?
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn enforces_executable_allowlist_and_protects_os_processes() {
        let mgr = NativeProcessManager::new();
        assert!(mgr.resolve("notepad").is_some());
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            if std::path::PathBuf::from(local)
                .join(r"Programs\Opera\opera.exe")
                .is_file()
            {
                assert!(mgr.resolve("opera").is_some());
                assert!(mgr.resolve("opera browser").is_some());
            }
        }
        assert!(mgr.resolve("evil_malware").is_none());
        assert!(matches!(
            mgr.launch_application("unapproved_binary", &[]),
            Err(ProcessError::UnapprovedApplication(_))
        ));
        assert!(matches!(
            NativeProcessManager::close_application("lsass.exe", true),
            Err(ProcessError::CriticalProcessProtected(_))
        ));
        assert!(!NativeProcessManager::list_processes(10).is_empty());
    }
}
