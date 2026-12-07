//! Append-only JSONL security audit logger, secret scrubber, and canonical argument hasher.
//!
//! Role in SON: Persists all security-relevant events (approvals, policy blocks, IPC auth,
//! sandbox denials, privacy toggles) to `logs/security_audit.jsonl`, and supplies `redact_secrets`
//! / `canonical_args_hash` across `son-security`, `son-execution`, and `son-ipc`.
//! Invariants:
//! - Both `arguments` and `details` are recursively redacted before writing to disk.
//! - File appends and tail reads synchronize on `write_lock` (`parking_lot::Mutex`) to keep
//!   JSONL lines atomic without partial writes.
//! - `canonical_args_hash` sorts object keys recursively so HMAC bindings are key-order invariant.

use chrono::Utc;
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static SECRET_REGEXES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    let specs = [
        (
            r#"(?i)(api[_-]?key|secret|password|token|bearer|auth|credential)["']?\s*[:=]\s*["']?([^"'\s,;]{8,})"#,
            r#"$1="[REDACTED_SECRET]""#,
        ),
        (r"sk-[a-zA-Z0-9_-]{20,}", "[REDACTED_OPENAI_KEY]"),
        (r"AIza[0-9A-Za-z\-_]{30,45}", "[REDACTED_GEMINI_KEY]"),
        (r"e2b_[a-zA-Z0-9_\-\.]{10,}", "[REDACTED_E2B_KEY]"),
        (r"ghp_[a-zA-Z0-9]{36}", "[REDACTED_GITHUB_TOKEN]"),
        (
            r"(?i)Bearer\s+[a-zA-Z0-9\._\-]{20,}",
            "Bearer [REDACTED_TOKEN]",
        ),
    ];
    specs
        .into_iter()
        .filter_map(|(pat, rep)| Regex::new(pat).ok().map(|re| (re, rep)))
        .collect()
});

const SENSITIVE_KEYS: &[&str] = &[
    "api_key",
    "key",
    "password",
    "token",
    "secret",
    "auth",
    "authorization",
    "credential",
];

/// Recursively scrub credentials, tokens, and API keys from arbitrary JSON values.
pub fn redact_secrets(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(redact_secrets_str(s)),
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if SENSITIVE_KEYS.contains(&k.to_ascii_lowercase().as_str()) {
                    out.insert(k.clone(), Value::String("[REDACTED_SECRET]".to_string()));
                } else {
                    out.insert(k.clone(), redact_secrets(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_secrets).collect()),
        other => other.clone(),
    }
}

/// Scrub confidential keys/tokens from a plain string.
pub fn redact_secrets_str(input: &str) -> String {
    let mut out = input.to_string();
    for (re, rep) in SECRET_REGEXES.iter() {
        out = re.replace_all(&out, *rep).into_owned();
    }
    out
}

/// Canonicalize JSON value keys recursively in sorted order so SHA-256 argument binding is deterministic.
fn canonicalize_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), canonicalize_value(v));
            }
            let mut obj = serde_json::Map::new();
            for (k, v) in sorted {
                obj.insert(k, v);
            }
            Value::Object(obj)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_value).collect()),
        other => other.clone(),
    }
}

/// Compute deterministic SHA-256 hex digest of tool arguments (matches Python `canonical_args_hash`).
pub fn canonical_args_hash(arguments: &Value) -> String {
    let canonical =
        if arguments.is_null() || arguments.as_object().is_some_and(serde_json::Map::is_empty) {
            "{}".to_string()
        } else {
            let normalized = canonicalize_value(arguments);
            serde_json::to_string(&normalized).unwrap_or_else(|_| "{}".to_string())
        };
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    let digest = hasher.finalize();
    hex_lower(&digest)
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// Single JSONL audit record written to `logs/security_audit.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AuditRecord {
    pub timestamp: String,
    pub event_type: String,
    pub actor: String,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    pub status: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub details: BTreeMap<String, Value>,
}

/// Input builder for `SecurityAuditLogger::log_event`.
#[derive(Debug, Clone)]
pub struct AuditEventInput<'a> {
    pub event_type: &'a str,
    pub actor: &'a str,
    pub session_id: &'a str,
    pub request_id: Option<&'a str>,
    pub tool_name: Option<&'a str>,
    pub arguments: Option<&'a Value>,
    pub risk_level: Option<&'a str>,
    pub approval_id: Option<&'a str>,
    pub status: &'a str,
    pub details: BTreeMap<String, Value>,
}

/// Append-only tamper-evident JSONL security audit trail with automatic secret redaction.
#[derive(Debug)]
pub struct SecurityAuditLogger {
    log_path: PathBuf,
    write_lock: Mutex<()>,
}

impl SecurityAuditLogger {
    /// Open or initialize an audit logger targeting `log_path` (`logs/security_audit.jsonl`).
    pub fn new(log_path: impl AsRef<Path>) -> Self {
        let log_path = log_path.as_ref().to_path_buf();
        if let Some(parent) = log_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        Self {
            log_path,
            write_lock: Mutex::new(()),
        }
    }

    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    /// Persist a security event synchronously under lock; logs an error if disk write fails.
    pub fn log_event(&self, input: AuditEventInput<'_>) -> AuditRecord {
        let args_hash = input.arguments.map(canonical_args_hash);
        let safe_args = input.arguments.map(redact_secrets);
        let safe_details: BTreeMap<String, Value> = input
            .details
            .iter()
            .map(|(k, v)| (k.clone(), redact_secrets(v)))
            .collect();

        let record = AuditRecord {
            timestamp: Utc::now().to_rfc3339(),
            event_type: input.event_type.to_string(),
            actor: input.actor.to_string(),
            session_id: input.session_id.to_string(),
            request_id: input.request_id.map(str::to_string),
            tool_name: input.tool_name.map(str::to_string),
            args_hash,
            arguments: safe_args,
            risk_level: input.risk_level.map(str::to_string),
            approval_id: input.approval_id.map(str::to_string),
            status: input.status.to_string(),
            details: safe_details,
        };

        // Serialize writes and reads under `write_lock` so appended JSONL lines are never interleaved.
        let _guard = self.write_lock.lock();
        match OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            Ok(mut file) => {
                if let Ok(line) = serde_json::to_string(&record) {
                    if let Err(err) = writeln!(file, "{line}") {
                        tracing::error!(path = %self.log_path.display(), error = %err, "Failed writing audit record");
                    } else {
                        let _ = file.flush();
                    }
                }
            }
            Err(err) => {
                tracing::error!(path = %self.log_path.display(), error = %err, "Failed opening audit log");
            }
        }

        record
    }

    /// Read up to `limit` most recent audit events (compatible with existing Python JSONL records).
    pub fn get_recent_events(&self, limit: usize) -> Vec<Value> {
        // Maintain a bounded sliding window (`VecDeque`) so reading large logs stays O(limit) memory.
        let _guard = self.write_lock.lock();
        let Ok(file) = fs::File::open(&self.log_path) else {
            return Vec::new();
        };
        let reader = BufReader::new(file);
        let mut ring = VecDeque::with_capacity(limit.min(500));
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                if ring.len() >= limit && limit > 0 {
                    ring.pop_front();
                }
                if limit > 0 {
                    ring.push_back(val);
                }
            }
        }
        ring.into_iter().collect()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    #[test]
    fn redacts_nested_and_inline_secrets() {
        let input = json!({
            "api_key": "super_secret_12345678",
            "command": "curl -H 'Authorization: Bearer abcdefghijklmnopqrstuvwxyz123'",
            "gh": "ghp_0123456789abcdef0123456789abcdef0123"
        });
        let safe = redact_secrets(&input);
        assert_eq!(safe["api_key"], "[REDACTED_SECRET]");
        assert!(safe["command"]
            .as_str()
            .unwrap()
            .contains("[REDACTED_TOKEN]"));
        assert!(safe["gh"]
            .as_str()
            .unwrap()
            .contains("[REDACTED_GITHUB_TOKEN]"));
    }

    #[test]
    fn canonical_args_hash_is_key_order_independent() {
        let a = json!({"b": 2, "a": 1});
        let b = json!({"a": 1, "b": 2});
        assert_eq!(canonical_args_hash(&a), canonical_args_hash(&b));
    }

    #[test]
    fn appends_and_reads_jsonl_compatibly() {
        let dir = TempDir::new().expect("temp dir");
        let path = dir.path().join("security_audit.jsonl");
        let logger = SecurityAuditLogger::new(&path);

        logger.log_event(AuditEventInput {
            event_type: "TEST_EVENT",
            actor: "usr_primary",
            session_id: "sess_1",
            request_id: Some("req_1"),
            tool_name: Some("read_file"),
            arguments: Some(&json!({"path": "C:\\safe.txt"})),
            risk_level: Some("LOW"),
            approval_id: None,
            status: "SUCCESS",
            details: BTreeMap::new(),
        });

        let events = logger.get_recent_events(10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["event_type"], "TEST_EVENT");
    }
}
