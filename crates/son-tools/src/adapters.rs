//! Constrained CLI adapters for Docker, Git, and VS Code (`son-tools`).
//!
//! Role in SON: Invoked by built-in tool handlers in `son-core` to run specific allowlisted
//! developer operations without exposing raw shells.
//! Invariants:
//! - Every command executes through `son_windows::ControlledShellRunner` (argument-array
//!   invocation, no shell interpolation).
//! - Container names are strictly validated by `validate_container_name` against shell
//!   metacharacters and length bounds.
//! - Workspace paths passed to `VscodeAdapter::open_workspace` are checked via `SafeFilesystem`.

use son_windows::shell::{ControlledShellRunner, ShellError, ShellOutput};
use std::path::Path;
use thiserror::Error;

/// Errors returned by `DockerAdapter`, `GitAdapter`, and `VscodeAdapter`.
#[derive(Debug, Error)]
pub enum AdapterError {
    #[error("Shell execution error: {0}")]
    Shell(#[from] ShellError),

    #[error("Invalid identifier '{0}'")]
    InvalidIdentifier(String),
}

/// Validates a Docker container name/ID against an explicit character allowlist to block flag/shell injection.
fn validate_container_name(name: &str) -> Result<String, AdapterError> {
    let trimmed = name.trim();
    let valid = !trimmed.is_empty()
        && trimmed.len() <= 128
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'));
    if !valid {
        return Err(AdapterError::InvalidIdentifier(name.to_string()));
    }
    Ok(trimmed.to_string())
}

fn s(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_string()).collect()
}

/// Safe Docker CLI adapter routed exclusively through `ControlledShellRunner`.
#[derive(Debug, Clone)]
pub struct DockerAdapter;

impl DockerAdapter {
    pub async fn check_status() -> Result<ShellOutput, AdapterError> {
        let runner = ControlledShellRunner::default();
        Ok(runner
            .run(
                "docker",
                &s(&["info", "--format", "{{.ServerVersion}}"]),
                None,
                10,
            )
            .await?)
    }

    pub async fn list_containers(all_containers: bool) -> Result<ShellOutput, AdapterError> {
        let runner = ControlledShellRunner::default();
        let mut args = vec!["ps".to_string()];
        if all_containers {
            args.push("-a".to_string());
        }
        args.push("--format".to_string());
        args.push("{{.ID}}\t{{.Names}}\t{{.Status}}\t{{.Ports}}".to_string());
        Ok(runner.run("docker", &args, None, 15).await?)
    }

    pub async fn inspect_container(container: &str) -> Result<ShellOutput, AdapterError> {
        let clean = validate_container_name(container)?;
        let runner = ControlledShellRunner::default();
        Ok(runner
            .run("docker", &s(&["inspect", &clean]), None, 10)
            .await?)
    }

    pub async fn start(container: &str) -> Result<ShellOutput, AdapterError> {
        let clean = validate_container_name(container)?;
        let runner = ControlledShellRunner::default();
        Ok(runner
            .run("docker", &s(&["start", &clean]), None, 30)
            .await?)
    }

    pub async fn stop(container: &str, timeout_secs: u64) -> Result<ShellOutput, AdapterError> {
        let clean = validate_container_name(container)?;
        let t = timeout_secs.clamp(1, 60).to_string();
        let runner = ControlledShellRunner::default();
        Ok(runner
            .run("docker", &s(&["stop", "-t", &t, &clean]), None, 35)
            .await?)
    }

    pub async fn restart(container: &str) -> Result<ShellOutput, AdapterError> {
        let clean = validate_container_name(container)?;
        let runner = ControlledShellRunner::default();
        Ok(runner
            .run("docker", &s(&["restart", &clean]), None, 30)
            .await?)
    }

    pub async fn logs(container: &str, lines: u32) -> Result<ShellOutput, AdapterError> {
        let clean = validate_container_name(container)?;
        let n = lines.clamp(1, 500).to_string();
        let runner = ControlledShellRunner::default();
        Ok(runner
            .run("docker", &s(&["logs", "--tail", &n, &clean]), None, 15)
            .await?)
    }
}

/// Safe read-only Git CLI adapter (`status`, `log`, `diff`) via `ControlledShellRunner`.
#[derive(Debug, Clone)]
pub struct GitAdapter;

impl GitAdapter {
    pub async fn status(repo_dir: Option<&Path>) -> Result<ShellOutput, AdapterError> {
        let runner = ControlledShellRunner::default();
        Ok(runner
            .run("git", &s(&["status", "--short", "--branch"]), repo_dir, 10)
            .await?)
    }

    pub async fn log(repo_dir: Option<&Path>, limit: u32) -> Result<ShellOutput, AdapterError> {
        let n = limit.clamp(1, 50).to_string();
        let runner = ControlledShellRunner::default();
        Ok(runner
            .run("git", &s(&["log", "-n", &n, "--oneline"]), repo_dir, 10)
            .await?)
    }

    pub async fn diff(
        repo_dir: Option<&Path>,
        stat_only: bool,
    ) -> Result<ShellOutput, AdapterError> {
        let args = if stat_only {
            s(&["diff", "--stat"])
        } else {
            s(&["diff"])
        };
        let runner = ControlledShellRunner::default();
        Ok(runner.run("git", &args, repo_dir, 15).await?)
    }
}

/// Safe VS Code CLI adapter validating workspace paths through `SafeFilesystem`.
#[derive(Debug, Clone)]
pub struct VscodeAdapter;

impl VscodeAdapter {
    pub async fn version() -> Result<ShellOutput, AdapterError> {
        let runner = ControlledShellRunner::default();
        Ok(runner.run("code", &s(&["--version"]), None, 10).await?)
    }

    pub async fn open_workspace(path: &str) -> Result<ShellOutput, AdapterError> {
        let validated = son_windows::SafeFilesystem::validate_path(path, false)
            .map_err(|e| AdapterError::InvalidIdentifier(e.to_string()))?;
        let path_str = validated.display().to_string();
        let runner = ControlledShellRunner::default();
        Ok(runner.run("code", &[path_str], None, 15).await?)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn validates_container_names_against_injection() {
        assert!(validate_container_name("son-redis_1.0").is_ok());
        assert!(validate_container_name("evil; rm -rf /").is_err());
        assert!(validate_container_name("").is_err());
    }
}
