//! Deterministic Python runtime discovery and offline dependency inspection.
//!
//! # Resolution Order (Phase 3 Contract)
//! 1. SON-managed runtime (`<root>/python/.venv/Scripts/python.exe`, `<exe_dir>/python-runtime/python.exe`, etc.)
//! 2. Explicitly configured runtime (`SonConfig.python.configured_executable` / `SON_PYTHON_EXE`)
//! 3. Unavailable — NEVER silently uses arbitrary `PATH` Python unless `allow_system_python_fallback = true`.

use crate::error::PythonRuntimeError;
use serde::{Deserialize, Serialize};
use son_config::SonConfig;
use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Minimum Python version supported by SON V4.7 workers.
pub const MIN_PYTHON_VERSION: (u32, u32) = (3, 12);
/// Exclusive upper major.minor bound supported by SON V4.7 workers.
pub const MAX_PYTHON_EXCLUSIVE: (u32, u32) = (3, 15);

/// Origin of a validated Python executable selected for worker hosting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PythonRuntimeSource {
    SonManaged,
    ExplicitlyConfigured,
    SystemFallback,
    Unavailable,
}

impl PythonRuntimeSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SonManaged => "son_managed",
            Self::ExplicitlyConfigured => "explicitly_configured",
            Self::SystemFallback => "system_fallback",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Discovered Python interpreter metadata and compatibility verdict.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PythonRuntimeInfo {
    pub available: bool,
    pub source: PythonRuntimeSource,
    pub executable_path: Option<PathBuf>,
    pub base_prefix: Option<PathBuf>,
    pub is_venv: bool,
    pub version_string: Option<String>,
    pub major: Option<u32>,
    pub minor: Option<u32>,
    pub uv_available: bool,
    pub uv_version: Option<String>,
    pub reason: String,
}

impl Default for PythonRuntimeInfo {
    fn default() -> Self {
        Self {
            available: false,
            source: PythonRuntimeSource::Unavailable,
            executable_path: None,
            base_prefix: None,
            is_venv: false,
            version_string: None,
            major: None,
            minor: None,
            uv_available: false,
            uv_version: None,
            reason: "Not yet discovered".to_string(),
        }
    }
}

/// Installed-dependency probe result returned by `inspect_worker_dependencies`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PythonEnvironmentCheck {
    pub runtime_available: bool,
    pub python_version: Option<String>,
    pub packages: BTreeMap<String, Option<String>>,
    pub missing_packages: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawProbeOutput {
    version: String,
    major: u32,
    minor: u32,
    #[serde(default)]
    base_prefix: String,
    #[serde(default)]
    is_venv: bool,
}

/// Sanitizes child environment variables so discovery probes never leak SON secrets.
pub fn apply_clean_python_env(cmd: &mut Command, exe_dir: Option<&Path>, temp_dir: Option<&Path>) {
    cmd.env_clear();
    if let Ok(sr) = env::var("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", sr);
    } else {
        cmd.env("SYSTEMROOT", r"C:\Windows");
    }
    if let Ok(windir) = env::var("WINDIR") {
        cmd.env("WINDIR", windir);
    }
    if let Some(tmp) = temp_dir {
        cmd.env("TEMP", tmp);
        cmd.env("TMP", tmp);
    } else if let Ok(tmp) = env::var("TEMP") {
        cmd.env("TEMP", tmp.clone());
        cmd.env("TMP", tmp);
    }
    // Keep PATH narrowly scoped to the venv/runtime directory + Windows system dirs.
    let mut path_parts = Vec::new();
    if let Some(dir) = exe_dir {
        path_parts.push(dir.display().to_string());
    }
    path_parts.push(r"C:\Windows\System32".to_string());
    path_parts.push(r"C:\Windows".to_string());
    cmd.env("PATH", path_parts.join(";"));
    cmd.env("PYTHONUNBUFFERED", "1");
    cmd.env("PYTHONDONTWRITEBYTECODE", "1");
    cmd.env("PYTHONIOENCODING", "utf-8");
}

fn probe_uv_version() -> (bool, Option<String>) {
    let mut candidates = vec![PathBuf::from("uv")];
    if let Ok(up) = env::var("USERPROFILE") {
        candidates.push(PathBuf::from(up).join(".local").join("bin").join("uv.exe"));
    }
    for cand in candidates {
        if let Ok(out) = Command::new(&cand).arg("--version").output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    return (true, Some(text));
                }
            }
        }
    }
    (false, None)
}

/// Probes an explicit Python executable path and validates its version against `[MIN, MAX)`.
pub fn validate_python_executable(
    exe: &Path,
    source: PythonRuntimeSource,
) -> Result<PythonRuntimeInfo, PythonRuntimeError> {
    if !exe.is_file() {
        return Err(PythonRuntimeError::RuntimeUnavailable(format!(
            "Python executable '{}' does not exist",
            exe.display()
        )));
    }
    let mut cmd = Command::new(exe);
    apply_clean_python_env(&mut cmd, exe.parent(), None);
    cmd.args([
        "-I",
        "-B",
        "-c",
        "import json, sys; print(json.dumps({'version': f'{sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}', 'major': sys.version_info.major, 'minor': sys.version_info.minor, 'base_prefix': sys.base_prefix, 'is_venv': sys.prefix != sys.base_prefix}))",
    ]);
    let out = cmd.output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(PythonRuntimeError::RuntimeUnavailable(format!(
            "Python probe failed at '{}': {}",
            exe.display(),
            stderr.trim()
        )));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed: RawProbeOutput = serde_json::from_str(stdout.trim()).map_err(|e| {
        PythonRuntimeError::RuntimeUnavailable(format!(
            "Malformed Python version probe output from '{}': {e}",
            exe.display()
        ))
    })?;

    let ver = (parsed.major, parsed.minor);
    if ver < MIN_PYTHON_VERSION || ver >= MAX_PYTHON_EXCLUSIVE {
        return Err(PythonRuntimeError::UnsupportedPythonVersion {
            path: exe.display().to_string(),
            found: parsed.version,
            minimum: format!("{}.{}", MIN_PYTHON_VERSION.0, MIN_PYTHON_VERSION.1),
            maximum_exclusive: format!("{}.{}", MAX_PYTHON_EXCLUSIVE.0, MAX_PYTHON_EXCLUSIVE.1),
        });
    }

    let (uv_available, uv_version) = probe_uv_version();
    let pyvenv_nearby = exe
        .parent()
        .and_then(Path::parent)
        .is_some_and(|root| root.join("pyvenv.cfg").is_file());
    Ok(PythonRuntimeInfo {
        available: true,
        source,
        executable_path: Some(exe.to_path_buf()),
        base_prefix: (!parsed.base_prefix.is_empty()).then(|| PathBuf::from(parsed.base_prefix)),
        is_venv: parsed.is_venv || pyvenv_nearby,
        version_string: Some(parsed.version),
        major: Some(parsed.major),
        minor: Some(parsed.minor),
        uv_available,
        uv_version,
        reason: "Compatible Python runtime verified".to_string(),
    })
}

/// Discovers Python following strict V4.7 precedence without arbitrary `PATH` leakage.
pub fn discover_python_runtime(config: &SonConfig) -> PythonRuntimeInfo {
    let (uv_available, uv_version) = probe_uv_version();
    if !config.python.enabled {
        return PythonRuntimeInfo {
            available: false,
            source: PythonRuntimeSource::Unavailable,
            uv_available,
            uv_version,
            reason: "Python extensions disabled by configuration".to_string(),
            ..Default::default()
        };
    }

    // 1. Check SON-managed virtualenvs / bundled python-runtime directories first.
    let mut managed_candidates = vec![
        config
            .paths
            .python_dir
            .join(".venv")
            .join("Scripts")
            .join("python.exe"),
        config
            .paths
            .root_dir
            .join("python-runtime")
            .join("python.exe"),
        config
            .paths
            .data_dir
            .join("python-runtime")
            .join("python.exe"),
    ];
    if let Ok(exe_path) = env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            managed_candidates.push(exe_dir.join("python-runtime").join("python.exe"));
            managed_candidates.push(
                exe_dir
                    .join("python")
                    .join(".venv")
                    .join("Scripts")
                    .join("python.exe"),
            );
        }
    }
    let repo_managed = PathBuf::from(r"C:\AI\SON\python\.venv\Scripts\python.exe");
    if !managed_candidates.contains(&repo_managed) {
        managed_candidates.push(repo_managed);
    }

    let mut last_rejection: Option<String> = None;
    for candidate in managed_candidates {
        if candidate.is_file() {
            match validate_python_executable(&candidate, PythonRuntimeSource::SonManaged) {
                Ok(info) => return info,
                Err(e) => last_rejection = Some(e.to_string()),
            }
        }
    }

    // 2. Check explicitly configured Python executable (`config.python.configured_executable` / `SON_PYTHON_EXE`).
    if let Some(explicit) = &config.python.configured_executable {
        let exe = PathBuf::from(explicit);
        match validate_python_executable(&exe, PythonRuntimeSource::ExplicitlyConfigured) {
            Ok(info) => return info,
            Err(e) => last_rejection = Some(e.to_string()),
        }
    }

    // 3. Optional fallback only when explicitly enabled; disabled by default.
    if config.python.allow_system_python_fallback {
        for cand in [
            PathBuf::from(r"C:\Program Files\Python313\python.exe"),
            PathBuf::from(r"C:\Program Files\Python312\python.exe"),
        ] {
            if cand.is_file() {
                if let Ok(info) =
                    validate_python_executable(&cand, PythonRuntimeSource::SystemFallback)
                {
                    return info;
                }
            }
        }
    }

    PythonRuntimeInfo {
        available: false,
        source: PythonRuntimeSource::Unavailable,
        uv_available,
        uv_version,
        reason: last_rejection.unwrap_or_else(|| {
            "No SON-managed or configured Python >=3.12 runtime found (running in Rust-only base mode)"
                .to_string()
        }),
        ..Default::default()
    }
}

/// Checks installed versions for a set of package distribution names without modifying the environment.
pub fn inspect_worker_dependencies(
    runtime: &PythonRuntimeInfo,
    package_names: &[String],
) -> PythonEnvironmentCheck {
    let Some(exe) = runtime
        .executable_path
        .as_ref()
        .filter(|_| runtime.available)
    else {
        return PythonEnvironmentCheck {
            runtime_available: false,
            python_version: None,
            packages: BTreeMap::new(),
            missing_packages: package_names.to_vec(),
        };
    };

    let joined_pkgs = serde_json::to_string(package_names).unwrap_or_else(|_| "[]".to_string());
    let script = format!(
        "import importlib.metadata as m, importlib.util as u, json\npkgs = json.loads({joined_pkgs:?})\nout = {{}}\nfor p in pkgs:\n  try:\n    out[p] = m.version(p)\n  except Exception:\n    mod = p.replace('-', '_')\n    out[p] = 'stdlib-or-installed' if u.find_spec(mod) else None\nprint(json.dumps(out))"
    );
    let mut cmd = Command::new(exe);
    apply_clean_python_env(&mut cmd, exe.parent(), None);
    // Keep site-packages accessible in `.venv` while blocking user-site via `-s -B`.
    cmd.args(["-s", "-B", "-c", &script]);
    match cmd.output() {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if let Ok(map) = serde_json::from_str::<BTreeMap<String, Option<String>>>(stdout.trim())
            {
                let missing = map
                    .iter()
                    .filter_map(|(k, v)| if v.is_none() { Some(k.clone()) } else { None })
                    .collect();
                return PythonEnvironmentCheck {
                    runtime_available: true,
                    python_version: runtime.version_string.clone(),
                    packages: map,
                    missing_packages: missing,
                };
            }
        }
        _ => {}
    }
    PythonEnvironmentCheck {
        runtime_available: true,
        python_version: runtime.version_string.clone(),
        packages: BTreeMap::new(),
        missing_packages: package_names.to_vec(),
    }
}
