//! Safe Dynamic Start Menu Application Discovery via Win32 COM `IShellLinkW`.
//!
//! Resolves installed desktop `.lnk` shortcuts from official Start Menu `Programs`
//! directories while rejecting script interpreters, living-off-the-land admin hosts,
//! uninstallers, and executables outside installed Windows software directories.

use crate::process::ExecutableEntry;
use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use walkdir::WalkDir;
use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

const DISCOVERY_CACHE_TTL: Duration = Duration::from_secs(60);

const BLOCKED_SHORTCUT_EXES: &[&str] = &[
    "cmd.exe",
    "git-cmd.exe",
    "git-bash.exe",
    "bash.exe",
    "sh.exe",
    "powershell.exe",
    "pwsh.exe",
    "wscript.exe",
    "cscript.exe",
    "mshta.exe",
    "regsvr32.exe",
    "rundll32.exe",
    "certutil.exe",
    "bitsadmin.exe",
    "msiexec.exe",
    "control.exe",
    "mmc.exe",
    "regedit.exe",
    "schtasks.exe",
    "taskkill.exe",
    "format.com",
];

type ShortcutCache = Mutex<Option<(Instant, Vec<ExecutableEntry>)>>;
static DISCOVERED_APPS_CACHE: LazyLock<ShortcutCache> = LazyLock::new(|| Mutex::new(None));

/// Normalize a user app query / shortcut name (e.g. `"Visual Studio Code"` -> `"visual studio code"`).
pub fn normalize_app_key(raw: &str) -> String {
    raw.trim()
        .trim_end_matches(".lnk")
        .trim_end_matches(".exe")
        .to_ascii_lowercase()
}

/// Discovers installed desktop apps from Windows Start Menu `.lnk` shortcuts (60s cached).
pub fn discover_start_menu_apps() -> Vec<ExecutableEntry> {
    if let Ok(guard) = DISCOVERED_APPS_CACHE.lock() {
        if let Some((ts, ref cached)) = *guard {
            if ts.elapsed() < DISCOVERY_CACHE_TTL {
                return cached.clone();
            }
        }
    }

    let discovered = scan_start_menu_shortcuts();
    if let Ok(mut guard) = DISCOVERED_APPS_CACHE.lock() {
        *guard = Some((Instant::now(), discovered.clone()));
    }
    discovered
}

fn scan_start_menu_shortcuts() -> Vec<ExecutableEntry> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(pd) = env::var("ProgramData") {
        roots.push(PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"));
    } else {
        roots.push(PathBuf::from(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(appdata) = env::var("APPDATA") {
        roots.push(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }

    let allowed_roots = collect_approved_install_roots();
    let mut seen_keys = HashSet::new();
    let mut results = Vec::new();

    // Initialize apartment-threaded COM once for shortcut parsing on this thread.
    // SAFETY: Pair `CoUninitialize` strictly when `CoInitializeEx` returns success (`S_OK`/`S_FALSE`).
    let co_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        for entry in WalkDir::new(&root)
            .max_depth(5)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
        {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let is_lnk = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"));
            if !is_lnk {
                continue;
            }

            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let display_name = stem.trim().to_string();
            let key = normalize_app_key(&display_name);
            if key.is_empty()
                || key.contains("uninstall")
                || key.contains("readme")
                || key.contains("license")
                || key.contains("help")
                || seen_keys.contains(&key)
            {
                continue;
            }

            let Some(target) = resolve_lnk_target(path) else {
                continue;
            };
            if !is_safe_installed_executable(&target, &allowed_roots) {
                continue;
            }

            seen_keys.insert(key.clone());
            results.push(ExecutableEntry {
                key,
                binary: target,
                is_uri: false,
                description: format!("{display_name} (Installed Windows App)"),
            });
        }
    }

    if co_ok {
        // SAFETY: Balances `CoInitializeEx` above on the same thread.
        unsafe { CoUninitialize() };
    }

    results.sort_by(|a, b| a.key.cmp(&b.key));
    results
}

fn resolve_lnk_target(lnk_path: &Path) -> Option<String> {
    let lnk_str = lnk_path.to_str()?;
    // SAFETY: Standard Windows COM `ShellLink` -> `IPersistFile::Load` -> `IShellLinkW::GetPath` read-only query.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        persist.Load(&HSTRING::from(lnk_str), STGM_READ).ok()?;

        let mut buf = [0u16; 520];
        if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_err() {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let raw = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if raw.is_empty() {
            None
        } else {
            Some(raw)
        }
    }
}

fn collect_approved_install_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for var in [
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "LOCALAPPDATA",
        "APPDATA",
        "SystemRoot",
    ] {
        if let Ok(val) = env::var(var) {
            let p = PathBuf::from(val);
            if let Ok(canon) = p.canonicalize() {
                roots.push(canon);
            } else {
                roots.push(p);
            }
        }
    }
    roots
}

fn is_safe_installed_executable(target: &str, allowed_roots: &[PathBuf]) -> bool {
    let path = Path::new(target);
    if !path.is_file() {
        return false;
    }
    let Some(file_name) = path.file_name().and_then(|f| f.to_str()) else {
        return false;
    };
    let lower_name = file_name.to_ascii_lowercase();
    if !lower_name.ends_with(".exe") {
        return false;
    }
    if BLOCKED_SHORTCUT_EXES.contains(&lower_name.as_str()) {
        return false;
    }
    if lower_name.contains("unins") || lower_name.contains("uninstall") {
        return false;
    }

    let Ok(canon) = path.canonicalize() else {
        return false;
    };
    allowed_roots.iter().any(|root| canon.starts_with(root))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_script_interpreters_and_discovers_safe_apps() {
        let roots = collect_approved_install_roots();
        assert!(!is_safe_installed_executable(
            r"C:\Windows\System32\cmd.exe",
            &roots
        ));
        assert!(!is_safe_installed_executable(
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            &roots
        ));
        let apps = discover_start_menu_apps();
        assert!(apps
            .iter()
            .all(|a| !a.binary.to_ascii_lowercase().ends_with("cmd.exe")));
    }
}
