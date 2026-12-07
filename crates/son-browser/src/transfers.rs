//! Guarded browser file download and upload validation.
//!
//! # Role in SON
//! Separates risky file transfers from raw Chromium auto-downloads: downloads are fetched via
//! a dedicated `reqwest::Client` with manual redirect validation, size caps, path-traversal
//! confinement, executable/script rejection, SHA-256 hashing, and optional Windows Defender scan.
//! Uploads are pre-validated to block exfiltration of OS/secret paths before user confirmation.
//!
//! # Security & Persistence Invariants
//! - Redirects are disabled on `DOWNLOAD_HTTP_CLIENT` (`Policy::none()`) so every hop up to
//!   `MAX_REDIRECT_HOPS` passes through `BrowserNetworkPolicy::validate_redirect`.
//! - Executable extensions (`DANGEROUS_EXECUTABLE_EXTENSIONS`) and Windows PE (`MZ`) magic bytes
//!   are rejected before writing to disk; accepted files are never auto-executed.
//! - `allocate_unique_path` canonicalizes `download_dir` and verifies `target.starts_with(&canon_dir)`.

use crate::error::BrowserError;
use crate::policy::BrowserNetworkPolicy;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use son_security::audit::SecurityAuditLogger;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

// Manual redirect handling ensures each hop is re-checked against SSRF and cross-domain policy.
static DOWNLOAD_HTTP_CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(45))
        .tcp_nodelay(true)
        .build()
        .unwrap_or_else(|_| Client::new())
});

/// Hard upper bound (50 MiB) on downloaded and uploaded file sizes.
pub const DEFAULT_MAX_DOWNLOAD_BYTES: usize = 50 * 1024 * 1024;
const MAX_REDIRECT_HOPS: usize = 5;

// Extensions rejected outright on download to prevent accidental execution of active payloads.
const DANGEROUS_EXECUTABLE_EXTENSIONS: &[&str] = &[
    "exe", "bat", "cmd", "ps1", "psm1", "msi", "vbs", "vbe", "js", "jse", "wsf", "scr", "com",
    "dll", "hta", "cpl", "reg", "lnk", "pif",
];

/// Summary of a completed sandboxed download, including SHA-256 digest and scan status.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadOutcome {
    pub url: String,
    pub final_url: String,
    pub saved_path: PathBuf,
    pub filename: String,
    pub bytes_written: usize,
    pub sha256: String,
    pub detected_kind: String,
    pub executable_flagged: bool,
    pub malware_scan_status: String,
    pub notification: String,
}

/// Preflight summary shown to the user/approval gate before attaching a local file to a web form.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadApprovalSummary {
    pub local_file_path: PathBuf,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub destination_domain: String,
    pub approval_description: String,
}

/// Strip Windows-reserved characters, leading/trailing dots, and device names from a candidate filename.
pub fn sanitize_filename(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0'], "_");
    let clean = trimmed.trim_matches('.').trim();
    if clean.is_empty()
        || matches!(
            clean.to_ascii_uppercase().as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "LPT1"
        )
    {
        return "download.bin".to_string();
    }
    clean.chars().take(160).collect()
}

/// Allocate a collision-free file path confined inside `dir`, rejecting any path-traversal escape.
pub fn allocate_unique_path(dir: &Path, filename: &str) -> Result<PathBuf, BrowserError> {
    fs::create_dir_all(dir)?;
    let canon_dir = dir.canonicalize()?;
    let safe_name = sanitize_filename(filename);
    let path_obj = Path::new(&safe_name);
    let stem = path_obj
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = path_obj.extension().and_then(|e| e.to_str());

    let mut candidate_name = safe_name.clone();
    for idx in 0..1000usize {
        if idx > 0 {
            candidate_name = match ext {
                Some(e) => format!("{stem} ({idx}).{e}"),
                None => format!("{stem} ({idx})"),
            };
        }
        let target = canon_dir.join(&candidate_name);
        if !target.starts_with(&canon_dir) {
            return Err(BrowserError::DownloadRejected(
                "Path traversal detected in filename.".to_string(),
            ));
        }
        if !target.exists() {
            return Ok(target);
        }
    }
    Err(BrowserError::DownloadRejected(
        "Unable to allocate unique download filename.".to_string(),
    ))
}

/// Download a file strictly to `download_dir` verifying every redirect against `BrowserNetworkPolicy`,
/// computing SHA-256, inspecting magic bytes/extension, blocking over-limit payloads, optionally scanning
/// via Windows Defender if present, and NEVER executing the downloaded artifact.
pub async fn download_safely(
    raw_url: &str,
    suggested_filename: Option<&str>,
    download_dir: &Path,
    policy: &BrowserNetworkPolicy,
    max_bytes: usize,
    audit: Option<&SecurityAuditLogger>,
) -> Result<DownloadOutcome, BrowserError> {
    let cap = max_bytes.clamp(1024, DEFAULT_MAX_DOWNLOAD_BYTES);
    let mut current_url = policy
        .validate_navigation_url(raw_url, true, audit)?
        .url
        .to_string();

    // Manually follow up to MAX_REDIRECT_HOPS so each Location target is policy-checked.
    let mut resp = None;
    for _hop in 0..=MAX_REDIRECT_HOPS {
        let r = DOWNLOAD_HTTP_CLIENT
            .get(&current_url)
            .send()
            .await
            .map_err(|e| BrowserError::DownloadRejected(e.to_string()))?;
        if r.status().is_redirection() {
            let loc = r
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    BrowserError::DownloadRejected("Redirect missing Location header.".into())
                })?;
            let base = url::Url::parse(&current_url)
                .map_err(|e| BrowserError::DownloadRejected(e.to_string()))?;
            let next = base
                .join(loc)
                .map_err(|e| BrowserError::DownloadRejected(e.to_string()))?
                .to_string();
            let validated = policy.validate_redirect(&current_url, &next, false, true, audit)?;
            current_url = validated.url.to_string();
            continue;
        }
        resp = Some(r);
        break;
    }

    let resp = resp.ok_or_else(|| {
        BrowserError::DownloadRejected("Exceeded maximum safe redirect hops.".to_string())
    })?;

    if !resp.status().is_success() {
        return Err(BrowserError::DownloadRejected(format!(
            "HTTP {} while fetching '{}'.",
            resp.status(),
            current_url
        )));
    }

    // Fail fast on Content-Length before buffering body in memory, then re-check actual byte length.
    if let Some(len) = resp.content_length() {
        if len as usize > cap {
            return Err(BrowserError::DownloadRejected(format!(
                "Download size {len} exceeds maximum limit of {cap} bytes."
            )));
        }
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| BrowserError::DownloadRejected(e.to_string()))?;
    if bytes.len() > cap {
        return Err(BrowserError::DownloadRejected(format!(
            "Downloaded payload ({} bytes) exceeds limit ({cap} bytes).",
            bytes.len()
        )));
    }

    let inferred_name = suggested_filename
        .filter(|s| !s.trim().is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            url::Url::parse(&current_url)
                .ok()
                .and_then(|u| {
                    u.path_segments()
                        .and_then(|mut segs| segs.next_back().map(ToOwned::to_owned))
                })
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "downloaded_file.dat".to_string())
        });

    let safe_path = allocate_unique_path(download_dir, &inferred_name)?;
    let filename = safe_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("downloaded_file.dat")
        .to_string();

    let ext = safe_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    // Inspect leading magic bytes in addition to file extension to catch disguised PE binaries.
    let is_pe_magic = bytes.starts_with(b"MZ");
    let is_zip_magic = bytes.starts_with(b"PK\x03\x04");
    let is_pdf_magic = bytes.starts_with(b"%PDF");
    let is_png_magic = bytes.starts_with(b"\x89PNG");
    let executable_flagged = is_pe_magic || DANGEROUS_EXECUTABLE_EXTENSIONS.contains(&ext.as_str());

    if executable_flagged {
        return Err(BrowserError::DownloadRejected(format!(
            "Executable or script artifact '{filename}' blocked by download security policy (never auto-executed)."
        )));
    }

    let detected_kind = if is_pdf_magic {
        "application/pdf"
    } else if is_png_magic {
        "image/png"
    } else if is_zip_magic {
        "application/zip"
    } else {
        "text/plain-or-binary"
    }
    .to_string();

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let sha256 = hex_lower(&hasher.finalize());

    fs::write(&safe_path, &bytes)?;

    let scan_status = run_optional_local_defender_scan(&safe_path);
    let notification = format!(
        "Downloaded '{}' ({} bytes, sha256={}..., scan={}) cleanly to sandboxed directory. Never auto-executed.",
        filename,
        bytes.len(),
        &sha256[..12],
        scan_status
    );

    Ok(DownloadOutcome {
        url: raw_url.to_string(),
        final_url: current_url,
        saved_path: safe_path,
        filename,
        bytes_written: bytes.len(),
        sha256,
        detected_kind,
        executable_flagged: false,
        malware_scan_status: scan_status,
        notification,
    })
}

/// Validate an explicit user-selected file for high-risk upload confirmation.
pub fn validate_upload_target(
    local_path: &Path,
    destination_url: &str,
    policy: &BrowserNetworkPolicy,
    audit: Option<&SecurityAuditLogger>,
) -> Result<UploadApprovalSummary, BrowserError> {
    let target = policy.validate_navigation_url(destination_url, true, audit)?;
    if !local_path.is_file() {
        return Err(BrowserError::UploadRejected(format!(
            "Selected upload file '{}' does not exist.",
            local_path.display()
        )));
    }

    // Canonicalize before substring checks so relative `..` segments cannot bypass forbidden-path rules.
    let canon = local_path.canonicalize()?;
    let lower = canon.to_string_lossy().to_ascii_lowercase();
    for forbidden in [
        "c:\\windows",
        "c:\\program files",
        "c:\\programdata",
        ".ssh",
        "id_rsa",
        ".env",
        "credentials",
        "son_workflows.db",
        "security_audit.jsonl",
        "browser_profiles",
    ] {
        if lower.contains(forbidden) {
            return Err(BrowserError::UploadRejected(format!(
                "Security policy refuses uploading sensitive/system path '{}'.",
                canon.display()
            )));
        }
    }

    let meta = fs::metadata(&canon)?;
    if meta.len() > DEFAULT_MAX_DOWNLOAD_BYTES as u64 {
        return Err(BrowserError::UploadRejected(format!(
            "Upload file exceeds max allowed size ({} bytes).",
            meta.len()
        )));
    }

    // Stream-hash in 8 KiB chunks to compute SHA-256 without loading large uploads twice.
    let mut file = fs::File::open(&canon)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let sha256 = hex_lower(&hasher.finalize());
    let filename = canon
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string();

    Ok(UploadApprovalSummary {
        local_file_path: canon.clone(),
        filename: filename.clone(),
        size_bytes: meta.len(),
        sha256: sha256.clone(),
        destination_domain: target.host.clone(),
        approval_description: format!(
            "Upload explicit local file '{}' ({} bytes, sha256={}...) to verified destination '{}'.",
            canon.display(),
            meta.len(),
            &sha256[..12],
            target.host
        ),
    })
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

// Run Windows Defender custom file scan if installed; degrades gracefully when unavailable.
fn run_optional_local_defender_scan(path: &Path) -> String {
    let defender = Path::new(r"C:\Program Files\Windows Defender\MpCmdRun.exe");
    if !defender.is_file() {
        return "ScannerUnavailable".to_string();
    }
    match Command::new(defender)
        .args(["-Scan", "-ScanType", "3", "-File"])
        .arg(path)
        .output()
    {
        Ok(out) if out.status.success() => "ScannedClean".to_string(),
        Ok(out) => format!("ScanExitCode({})", out.status.code().unwrap_or(-1)),
        Err(_) => "ScannerUnavailable".to_string(),
    }
}
