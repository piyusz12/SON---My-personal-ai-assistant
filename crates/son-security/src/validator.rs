//! Tool output validation, byte-bounding, secret redaction, and untrusted fencing.
//!
//! Role in SON: Final gate in `son-core` / `son-tools` before tool outputs are
//! returned to the LLM prompt context or desktop UI.
//! Invariants:
//! - Truncates oversized output cleanly at a UTF-8 char boundary (`max_output_bytes`).
//! - Redacts credentials via `redact_secrets_str` prior to injection scanning.
//! - Wraps MCP tools (`mcp.*`) and external/file/shell tools in `UNTRUSTED_OUTPUT_TOOLS`
//!   inside `<untrusted_external_content>` passive isolation delimiters.

use crate::audit::redact_secrets_str;
use crate::audit::SecurityAuditLogger;
use crate::sanitizer::{detect_prompt_injection, wrap_untrusted_content};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_TOOL_OUTPUT_BYTES: usize = 512 * 1024;

const UNTRUSTED_OUTPUT_TOOLS: &[&str] = &[
    "read_file",
    "web_search",
    "read_webpage",
    "get_weather",
    "get_news",
    "database_query",
    "list_directory",
    "search_files",
    "execute_python_code",
    "execute_sandbox_command",
    "run_command",
    "run_terminal_command",
    "visual_ocr_read_screen",
];

/// Structured outcome produced by `ResultValidator::validate_and_sanitize`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolValidationResult {
    pub is_valid: bool,
    pub sanitized_output: String,
    pub original_length: usize,
    pub truncated: bool,
    pub contains_secrets_redacted: bool,
    pub contains_prompt_injection: bool,
    pub validation_notes: Vec<String>,
}

/// Validates, bounds, redacts, and fences tool outputs prior to LLM or UI return.
#[derive(Debug)]
pub struct ResultValidator {
    max_output_bytes: usize,
}

impl Default for ResultValidator {
    fn default() -> Self {
        Self::new(MAX_TOOL_OUTPUT_BYTES)
    }
}

impl ResultValidator {
    pub fn new(max_output_bytes: usize) -> Self {
        Self { max_output_bytes }
    }

    /// Truncates, redacts secrets, scans for prompt injection, and fences untrusted tool output.
    pub fn validate_and_sanitize(
        &self,
        tool_name: &str,
        raw_result: &Value,
        session_id: &str,
        force_wrap_untrusted: Option<bool>,
        audit: Option<&SecurityAuditLogger>,
    ) -> ToolValidationResult {
        let mut notes = Vec::new();

        let mut text = match raw_result {
            Value::Null => "Done.".to_string(),
            Value::String(s) => s.clone(),
            other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
        };

        let original_length = text.len();
        let mut truncated = false;

        // Enforce UTF-8-safe truncation before regex scanning to bound CPU and token cost.
        if text.len() > self.max_output_bytes {
            let mut cutoff = self.max_output_bytes;
            // Walk backward to the nearest valid UTF-8 character boundary.
            while cutoff > 0 && !text.is_char_boundary(cutoff) {
                cutoff -= 1;
            }
            text.truncate(cutoff);
            text.push_str("\n...[TRUNCATED DUE TO SIZE LIMIT]");
            truncated = true;
            notes.push(format!(
                "Truncated output to {} bytes",
                self.max_output_bytes
            ));
        }

        // Always redact secrets before wrapping so credentials never enter LLM context.
        let redacted = redact_secrets_str(&text);
        let contains_secrets_redacted = redacted != text;
        if contains_secrets_redacted {
            notes.push("Redacted sensitive credential patterns".to_string());
        }

        let (contains_prompt_injection, rules) = detect_prompt_injection(&redacted);
        if contains_prompt_injection {
            notes.push(format!("Prompt injection detected: {}", rules.join(", ")));
        }

        // All MCP tools and known external-data tools are wrapped unless explicitly overridden.
        let should_wrap = force_wrap_untrusted.unwrap_or_else(|| {
            tool_name.starts_with("mcp.") || UNTRUSTED_OUTPUT_TOOLS.contains(&tool_name)
        });

        let final_output = if should_wrap {
            wrap_untrusted_content(&redacted, tool_name, "tool_output", session_id, audit)
        } else {
            redacted
        };

        ToolValidationResult {
            is_valid: true,
            sanitized_output: final_output,
            original_length,
            truncated,
            contains_secrets_redacted,
            contains_prompt_injection,
            validation_notes: notes,
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn truncates_redacts_and_wraps_mcp_tool_output() {
        let rv = ResultValidator::new(64);
        let res = rv.validate_and_sanitize(
            "mcp.github.get_issue",
            &Value::String("ghp_0123456789abcdef0123456789abcdef0123 extra trailing text padding padding padding".to_string()),
            "sess_1",
            None,
            None,
        );
        assert!(res.truncated);
        assert!(res.sanitized_output.contains("<untrusted_external_content"));
        assert!(!res.sanitized_output.contains("ghp_012345"));
    }
}
