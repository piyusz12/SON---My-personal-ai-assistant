//! Fail-closed E2B cloud microVM sandbox client (`E2BSandboxClient`).
//!
//! Role in SON: Executes untrusted AI-generated Python, JavaScript, or shell snippets
//! inside ephemeral remote E2B microVMs (`son-ipc` `code_exec` and `son-tools`).
//! Invariants:
//! - `SandboxPolicy::allow_host_fallback` is permanently `false`; attempting to enable it
//!   returns `SandboxPolicyError::HostFallbackForbidden`.
//! - Missing `E2B_API_KEY`, network failures, or allocation errors fail closed immediately
//!   without ever falling back to local host shell execution.
//! - Allocated sandboxes are always issued a `DELETE /sandboxes/{id}` cleanup call after execution.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::env;
use std::time::{Duration, Instant};
use thiserror::Error;
use uuid::Uuid;

/// Policy validation errors raised before or during sandbox execution.
#[derive(Debug, Error)]
pub enum SandboxPolicyError {
    #[error(
        "Security Policy Violation: allow_host_fallback cannot be enabled under any circumstances."
    )]
    HostFallbackForbidden,

    #[error("Language '{0}' is not permitted in isolated sandbox.")]
    DisallowedLanguage(String),

    #[error("Code payload exceeds max_code_size_bytes ({0} > {1}).")]
    PayloadTooLarge(usize, usize),

    #[error("Timeout must be between 1 and {0} seconds.")]
    InvalidTimeout(u64),
}

/// Hard limits and security invariants enforced on every `SandboxExecutionRequest`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxPolicy {
    pub max_timeout_seconds: u64,
    pub allow_host_fallback: bool,
    pub permitted_languages: Vec<String>,
    pub max_code_size_bytes: usize,
}

impl Default for SandboxPolicy {
    fn default() -> Self {
        Self {
            max_timeout_seconds: 300,
            allow_host_fallback: false,
            permitted_languages: vec![
                "python".to_string(),
                "py".to_string(),
                "bash".to_string(),
                "sh".to_string(),
                "shell".to_string(),
                "javascript".to_string(),
                "js".to_string(),
            ],
            max_code_size_bytes: 100_000,
        }
    }
}

impl SandboxPolicy {
    /// Verifies that host fallback remains disabled.
    pub fn validate(&self) -> Result<(), SandboxPolicyError> {
        if self.allow_host_fallback {
            return Err(SandboxPolicyError::HostFallbackForbidden);
        }
        Ok(())
    }

    /// Validates language allowlist, non-empty bounded code size, and timeout bounds.
    pub fn validate_request(
        &self,
        req: &SandboxExecutionRequest,
    ) -> Result<String, SandboxPolicyError> {
        self.validate()?;
        let lang = req.language.trim().to_ascii_lowercase();
        if !self.permitted_languages.iter().any(|l| l == &lang) {
            return Err(SandboxPolicyError::DisallowedLanguage(req.language.clone()));
        }
        if req.code.is_empty() || req.code.len() > self.max_code_size_bytes {
            return Err(SandboxPolicyError::PayloadTooLarge(
                req.code.len(),
                self.max_code_size_bytes,
            ));
        }
        if req.timeout_seconds == 0 || req.timeout_seconds > self.max_timeout_seconds {
            return Err(SandboxPolicyError::InvalidTimeout(self.max_timeout_seconds));
        }
        Ok(lang)
    }
}

/// Input request payload for executing code inside an isolated E2B microVM.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxExecutionRequest {
    pub language: String,
    pub code: String,
    pub timeout_seconds: u64,
    pub session_id: String,
}

/// Captured stdout/stderr, exit code, and timing returned by `E2BSandboxClient::execute`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxExecutionResult {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub error_message: Option<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: f64,
    pub execution_id: String,
    pub sandbox_id: Option<String>,
}

/// Fail-closed E2B isolated microVM execution client (`allow_host_fallback = false` permanently).
#[derive(Debug, Clone)]
pub struct E2BSandboxClient {
    policy: SandboxPolicy,
    api_key: Option<String>,
    base_url: String,
    http: Client,
}

impl Default for E2BSandboxClient {
    fn default() -> Self {
        Self::new(env::var("E2B_API_KEY").ok())
    }
}

impl E2BSandboxClient {
    pub fn new(api_key: Option<String>) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            policy: SandboxPolicy::default(),
            api_key: api_key.filter(|k| !k.trim().is_empty()),
            base_url: "https://api.e2b.dev".to_string(),
            http,
        }
    }

    pub fn policy(&self) -> &SandboxPolicy {
        &self.policy
    }

    /// Execute AI-generated code or commands exclusively inside an isolated E2B microVM.
    /// Fails closed if `E2B_API_KEY` is unconfigured or E2B API is unreachable — never falls back to host shell.
    pub async fn execute(&self, request: SandboxExecutionRequest) -> SandboxExecutionResult {
        let start = Instant::now();
        let exec_id = Uuid::new_v4().to_string();

        let normalized_lang = match self.policy.validate_request(&request) {
            Ok(l) => l,
            Err(e) => {
                return SandboxExecutionResult {
                    success: false,
                    stdout: String::new(),
                    stderr: String::new(),
                    error_message: Some(e.to_string()),
                    exit_code: Some(-1),
                    duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                    execution_id: exec_id,
                    sandbox_id: None,
                };
            }
        };

        // Fail closed when no E2B API key is present; never fall back to local PowerShell/cmd.
        let Some(api_key) = self.api_key.as_deref() else {
            return SandboxExecutionResult {
                success: false,
                stdout: String::new(),
                stderr: String::new(),
                error_message: Some(
                    "E2B sandbox unavailable (E2B_API_KEY not set). Host execution fallback is strictly disabled by security policy.".to_string(),
                ),
                exit_code: Some(-1),
                duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                execution_id: exec_id,
                sandbox_id: None,
            };
        };

        // Call E2B Sandbox REST API cleanly; always fail closed on network/protocol failure.
        let create_resp = self
            .http
            .post(format!("{}/sandboxes", self.base_url))
            .bearer_auth(api_key)
            .json(&serde_json::json!({
                "templateID": "base",
                "timeout": request.timeout_seconds.min(300)
            }))
            .send()
            .await;

        let resp = match create_resp {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                let status = r.status();
                return SandboxExecutionResult {
                    success: false,
                    stdout: String::new(),
                    stderr: String::new(),
                    error_message: Some(format!(
                        "E2B sandbox allocation failed ({status}) for {normalized_lang}; host fallback permanently disabled."
                    )),
                    exit_code: Some(-1),
                    duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                    execution_id: exec_id,
                    sandbox_id: None,
                };
            }
            Err(e) => {
                return SandboxExecutionResult {
                    success: false,
                    stdout: String::new(),
                    stderr: String::new(),
                    error_message: Some(format!(
                        "E2B sandbox unreachable ({e}); host fallback permanently disabled."
                    )),
                    exit_code: Some(-1),
                    duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                    execution_id: exec_id,
                    sandbox_id: None,
                };
            }
        };

        let meta: serde_json::Value = resp.json().await.unwrap_or_default();
        let sandbox_id = meta
            .get("sandboxID")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);

        // Wrap non-shell languages inside an explicit interpreter invocation with JSON-escaped code.
        let result = if let Some(ref sb_id) = sandbox_id {
            let cmd = if matches!(normalized_lang.as_str(), "bash" | "sh" | "shell") {
                request.code.clone()
            } else if matches!(normalized_lang.as_str(), "javascript" | "js") {
                format!(
                    "node -e {}",
                    serde_json::to_string(&request.code).unwrap_or_default()
                )
            } else {
                format!(
                    "python3 -c {}",
                    serde_json::to_string(&request.code).unwrap_or_default()
                )
            };
            let run_resp = self
                .http
                .post(format!("{}/sandboxes/{sb_id}/commands", self.base_url))
                .bearer_auth(api_key)
                .json(&serde_json::json!({ "cmd": cmd, "timeout": request.timeout_seconds }))
                .send()
                .await;

            // Guaranteed cleanup regardless of run outcome.
            let _ = self
                .http
                .delete(format!("{}/sandboxes/{sb_id}", self.base_url))
                .bearer_auth(api_key)
                .send()
                .await;

            match run_resp {
                Ok(r) if r.status().is_success() => {
                    let body: serde_json::Value = r.json().await.unwrap_or_default();
                    let exit_code =
                        body.get("exitCode").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    SandboxExecutionResult {
                        success: exit_code == 0,
                        stdout: body
                            .get("stdout")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string(),
                        stderr: body
                            .get("stderr")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string(),
                        error_message: None,
                        exit_code: Some(exit_code),
                        duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                        execution_id: exec_id,
                        sandbox_id: Some(sb_id.clone()),
                    }
                }
                Ok(r) => SandboxExecutionResult {
                    success: false,
                    stdout: String::new(),
                    stderr: String::new(),
                    error_message: Some(format!("E2B command execution failed: {}", r.status())),
                    exit_code: Some(-1),
                    duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                    execution_id: exec_id,
                    sandbox_id: Some(sb_id.clone()),
                },
                Err(e) => SandboxExecutionResult {
                    success: false,
                    stdout: String::new(),
                    stderr: String::new(),
                    error_message: Some(format!("E2B command request error: {e}")),
                    exit_code: Some(-1),
                    duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                    execution_id: exec_id,
                    sandbox_id: Some(sb_id.clone()),
                },
            }
        } else {
            SandboxExecutionResult {
                success: false,
                stdout: String::new(),
                stderr: String::new(),
                error_message: Some("E2B did not return a sandboxID.".to_string()),
                exit_code: Some(-1),
                duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                execution_id: exec_id,
                sandbox_id: None,
            }
        };

        result
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn never_falls_back_to_host_and_rejects_allow_host_fallback() {
        let mut policy = SandboxPolicy::default();
        assert!(!policy.allow_host_fallback);
        policy.allow_host_fallback = true;
        assert!(matches!(
            policy.validate(),
            Err(SandboxPolicyError::HostFallbackForbidden)
        ));

        let client = E2BSandboxClient::new(None);
        let res = client
            .execute(SandboxExecutionRequest {
                language: "python".to_string(),
                code: "print('hi')".to_string(),
                timeout_seconds: 10,
                session_id: "test".to_string(),
            })
            .await;
        assert!(!res.success);
        assert!(res
            .error_message
            .as_deref()
            .unwrap_or_default()
            .contains("Host execution fallback is strictly disabled"));
    }
}
