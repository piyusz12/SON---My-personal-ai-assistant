//! Hardened, allowlisted subprocess runner blocking shell injection and unsafe PowerShell.
//!
//! Enforces a strict binary allowlist (`git`, `docker`, `code`, `powershell`,
//! `python`), rejects shell chaining/redirection metacharacters in every argument,
//! blocks dangerous PowerShell patterns (`-EncodedCommand`, `IEX`, `DownloadString`),
//! and bounds execution with wall-clock timeouts and stdout/stderr byte caps.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::process::Command;

/// Errors from allowlist enforcement, injection checks, timeouts, or process spawning.
#[derive(Debug, Error)]
pub enum ShellError {
    #[error("Security Error: Executable '{0}' is not allowed in ControlledShellRunner.")]
    UnapprovedExecutable(String),

    #[error("Security Error: Argument contains forbidden shell chaining/injection token: '{0}'")]
    ShellInjectionBlocked(String),

    #[error("Security Error: Forbidden PowerShell pattern detected: '{0}'")]
    ArbitraryPowershellBlocked(String),

    #[error("Invalid working directory: '{0}'")]
    InvalidWorkingDir(String),

    #[error("Command timed out after {0}s")]
    Timeout(u64),

    #[error("Process execution failed: {0}")]
    Io(#[from] std::io::Error),
}

/// Captured exit status, bounded stdout/stderr, and timing from `ControlledShellRunner`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShellOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
    pub truncated: bool,
}

static CHAIN_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| match Regex::new(r"[&|;`$><\r\n]") {
    Ok(r) => r,
    Err(_) => unreachable!(),
});

const APPROVED_SHELL_BINARIES: &[&str] = &[
    "git",
    "docker",
    "code",
    "powershell",
    "powershell.exe",
    "python",
];

const FORBIDDEN_PS_PATTERNS: &[&str] = &[
    "-encodedcommand",
    "-enc",
    "-ec",
    "-e ",
    "downloadstring",
    "invoke-expression",
    "iex ",
    "iex(",
    "irm ",
    "iwr ",
    "set-executionpolicy",
    "start-process",
    "net.webclient",
];

/// Hardened parameter-bound subprocess executor enforcing allowlists, arg safety, timeouts, and output caps.
#[derive(Debug)]
pub struct ControlledShellRunner {
    max_output_bytes: usize,
}

impl Default for ControlledShellRunner {
    fn default() -> Self {
        Self::new(64 * 1024)
    }
}

impl ControlledShellRunner {
    /// Construct a runner that caps combined stdout/stderr payloads at `max_output_bytes`.
    pub fn new(max_output_bytes: usize) -> Self {
        Self { max_output_bytes }
    }

    /// Validate `binary` against `APPROVED_SHELL_BINARIES` and scan `args` for injection/PowerShell risks.
    pub fn validate_args(binary: &str, args: &[String]) -> Result<(), ShellError> {
        let p = Path::new(binary);
        if p.components().count() > 1 {
            let norm_path = binary.replace('/', "\\").to_ascii_lowercase();
            let system_root = std::env::var("SystemRoot")
                .unwrap_or_else(|_| r"C:\Windows".to_string())
                .to_ascii_lowercase();
            if !norm_path.starts_with(&system_root) {
                return Err(ShellError::UnapprovedExecutable(binary.to_string()));
            }
        }
        let clean_bin = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(binary)
            .to_ascii_lowercase();

        if !APPROVED_SHELL_BINARIES.contains(&clean_bin.as_str()) {
            return Err(ShellError::UnapprovedExecutable(binary.to_string()));
        }

        let is_ps = clean_bin.starts_with("powershell");
        for arg in args {
            // Reject shell chaining, subshell, piping, redirection, and newline tokens in any arg.
            if CHAIN_TOKEN_RE.is_match(arg) {
                return Err(ShellError::ShellInjectionBlocked(arg.clone()));
            }
            if is_ps {
                // Block obfuscated or download-and-execute PowerShell invocation flags/cmdlets.
                let lower = arg.to_ascii_lowercase();
                for pat in FORBIDDEN_PS_PATTERNS {
                    if lower.contains(pat) {
                        return Err(ShellError::ArbitraryPowershellBlocked((*pat).to_string()));
                    }
                }
            }
        }
        Ok(())
    }

    /// Spawn an allowlisted executable directly (`shell=False`) with timeout and output capping.
    pub async fn run(
        &self,
        binary: &str,
        args: &[String],
        cwd: Option<&Path>,
        timeout_secs: u64,
    ) -> Result<ShellOutput, ShellError> {
        Self::validate_args(binary, args)?;

        if let Some(dir) = cwd {
            if !dir.is_dir() {
                return Err(ShellError::InvalidWorkingDir(dir.display().to_string()));
            }
        }

        // Detach stdin and enable `kill_on_drop(true)` so timed-out futures terminate the child cleanly.
        let mut cmd = Command::new(binary);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }

        let start = Instant::now();
        let mut child = cmd.spawn()?;
        let _job_guard = {
            let pid = child.id().ok_or_else(|| {
                std::io::Error::other("Spawned child process missing PID for WinJobObject isolation")
            })?;
            let job = crate::job_object::WinJobObject::create(crate::job_object::JobObjectLimits {
                kill_on_job_close: true,
                memory_limit_mb: Some(1024),
                active_process_limit: Some(4),
            })
            .map_err(|e| std::io::Error::other(format!("WinJobObject creation failed: {e}")))?;
            if let Err(e) = job.assign_pid(pid) {
                let _ = child.start_kill();
                return Err(ShellError::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("WinJobObject assign_pid failed: {e}"),
                )));
            }
            job
        };
        let out = tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait_with_output())
            .await
            .map_err(|_| ShellError::Timeout(timeout_secs))??;

        let mut truncated = false;
        let bound = |bytes: &[u8], truncated: &mut bool| -> String {
            if bytes.len() > self.max_output_bytes {
                *truncated = true;
                format!(
                    "{}\n...[OUTPUT TRUNCATED]",
                    String::from_utf8_lossy(&bytes[..self.max_output_bytes])
                )
            } else {
                String::from_utf8_lossy(bytes).trim().to_string()
            }
        };

        Ok(ShellOutput {
            exit_code: out.status.code().unwrap_or(-1),
            stdout: bound(&out.stdout, &mut truncated),
            stderr: bound(&out.stderr, &mut truncated),
            duration_ms: start.elapsed().as_millis() as u64,
            truncated,
        })
    }

    /// Pre-approved read-only `git status --short` command template.
    pub async fn git_status(&self, repo_path: &Path) -> Result<ShellOutput, ShellError> {
        self.run(
            "git",
            &["status".to_string(), "--short".to_string()],
            Some(repo_path),
            15,
        )
        .await
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn blocks_shell_chaining_arbitrary_powershell_and_unknown_binaries() {
        assert!(matches!(
            ControlledShellRunner::validate_args("cmd.exe", &["/c".into(), "dir".into()]),
            Err(ShellError::UnapprovedExecutable(_))
        ));
        assert!(matches!(
            ControlledShellRunner::validate_args("git", &["status; calc.exe".into()]),
            Err(ShellError::ShellInjectionBlocked(_))
        ));
        assert!(matches!(
            ControlledShellRunner::validate_args(
                "powershell",
                &["-EncodedCommand".into(), "AAAA".into()]
            ),
            Err(ShellError::ArbitraryPowershellBlocked(_))
        ));
    }

    #[tokio::test]
    async fn runs_git_status_safely() {
        let runner = ControlledShellRunner::default();
        let out = runner
            .git_status(Path::new(r"C:\AI\SON"))
            .await
            .expect("git status");
        assert_eq!(out.exit_code, 0);
    }
}
