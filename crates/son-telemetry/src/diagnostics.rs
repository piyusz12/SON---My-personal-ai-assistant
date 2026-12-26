//! Fail-safe bounded diagnostic ring buffer, secret scrubbing, and rotating JSONL sink.
//!
//! Role in SON architecture:
//! - Captures structured `DiagnosticRecord` events across `son-runtime`, `son-core`,
//!   and `son-ipc` for live health inspection (`diagnostics` IPC action) and post-mortem
//!   analysis (`logs/diagnostics_v45.jsonl`).
//! - Defines `OperationErrorClass`, which drives retry vs. halt decisions in
//!   `RuntimeSupervisor`, `CircuitBreakerRegistry`, and `ModelResourceManager`.
//!
//! Crucial invariants:
//! - All recorded messages and correlation IDs pass through `scrub_sensitive_text`
//!   before entering memory or disk.
//! - Disk write errors never panic or block callers; failures flip `sink_healthy` to
//!   `false` while keeping the in-memory ring buffer operational.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_DIAGNOSTIC_MESSAGE_CHARS: usize = 512;
const DEFAULT_DIAGNOSTIC_CAPACITY: usize = 500;
const DEFAULT_SLOW_OP_MS: f64 = 1000.0;

/// Severity level attached to a `DiagnosticRecord`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Trace,
    Info,
    Warn,
    Error,
    Critical,
}

/// Canonical error taxonomy guiding bounded retries, circuit breakers, and user-action halts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OperationErrorClass {
    #[default]
    None,
    Transient,
    Configuration,
    Authentication,
    MissingDependency,
    ResourceExhaustion,
    ProcessTerminated,
    Permanent,
    UserInterventionRequired,
}

impl OperationErrorClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Transient => "transient",
            Self::Configuration => "configuration",
            Self::Authentication => "authentication",
            Self::MissingDependency => "missing_dependency",
            Self::ResourceExhaustion => "resource_exhaustion",
            Self::ProcessTerminated => "process_terminated",
            Self::Permanent => "permanent",
            Self::UserInterventionRequired => "user_intervention_required",
        }
    }

    /// True when automatic retries cannot fix the fault and user action is required.
    pub fn requires_user_action(self) -> bool {
        matches!(
            self,
            Self::Configuration
                | Self::Authentication
                | Self::MissingDependency
                | Self::UserInterventionRequired
        )
    }
}

/// High-level diagnostic event category for filtering and counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticCategory {
    Operation,
    Error,
    SlowOperation,
    Recovery,
    HealthTransition,
    ResourcePressure,
    CircuitBreaker,
    Lifecycle,
}

/// One structured diagnostic entry stored in the ring buffer and JSONL log.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiagnosticRecord {
    pub seq: u64,
    pub timestamp_epoch: f64,
    pub severity: DiagnosticSeverity,
    pub category: DiagnosticCategory,
    pub component: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routine_id: Option<String>,
    pub operation: String,
    pub duration_ms: f64,
    pub result: String,
    pub error_class: OperationErrorClass,
    pub message: String,
}

/// Point-in-time diagnostic counters and filtered recent records for IPC/UI inspection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiagnosticsSnapshot {
    pub total_recorded: u64,
    pub buffered_count: usize,
    pub errors_total: u64,
    pub slow_operations_total: u64,
    pub recovery_events_total: u64,
    pub sink_healthy: bool,
    pub failure_counters: BTreeMap<String, u64>,
    pub restart_counters: BTreeMap<String, u64>,
    pub records: Vec<DiagnosticRecord>,
}

/// Deterministic secret & payload scrubbing preserving failure root cause while removing tokens, keys, cookies, and PEMs.
pub fn scrub_sensitive_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("begin rsa private key")
        || lower.contains("begin private key")
        || lower.contains("begin openssh private key")
    {
        return "[REDACTED_PRIVATE_KEY]".to_string();
    }

    // Check prefixes/tokens for common API key formats and key=value / key:value secret pairs.
    let mut out = String::with_capacity(trimmed.len().min(MAX_DIAGNOSTIC_MESSAGE_CHARS));
    for (idx, word) in trimmed.split_whitespace().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        out.push_str(&scrub_secret_token(word, true));
        if out.len() >= MAX_DIAGNOSTIC_MESSAGE_CHARS {
            out.truncate(MAX_DIAGNOSTIC_MESSAGE_CHARS);
            out.push_str("...");
            break;
        }
    }

    // Mask "Bearer <secret>" sequences cleanly across adjacent tokens.
    if out.contains("Bearer ") || out.contains("bearer ") {
        let mut masked = String::with_capacity(out.len());
        let mut iter = out.split_whitespace().peekable();
        while let Some(tok) = iter.next() {
            if !masked.is_empty() {
                masked.push(' ');
            }
            if tok.eq_ignore_ascii_case("Bearer") && iter.peek().is_some() {
                masked.push_str("Bearer [REDACTED]");
                let _ = iter.next();
            } else {
                masked.push_str(tok);
            }
        }
        return masked;
    }

    out
}

/// Untruncated, newline- & whitespace-preserving secret redactor for cloud-bound AI context (`SON V5.1`).
pub fn scrub_context_untruncated(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("-----begin rsa private key-----")
        || lower.contains("-----begin private key-----")
        || lower.contains("-----begin openssh private key-----")
    {
        return "[REDACTED_PRIVATE_KEY]".to_string();
    }

    let mut out = String::with_capacity(raw.len());
    for line in raw.split_inclusive('\n') {
        let has_nl = line.ends_with('\n');
        let line_body = if has_nl {
            &line[..line.len() - 1]
        } else {
            line
        };
        let has_cr = line_body.ends_with('\r');
        let clean_line = if has_cr {
            &line_body[..line_body.len() - 1]
        } else {
            line_body
        };

        out.push_str(&scrub_single_line_preserve_spaces(clean_line));
        if has_cr {
            out.push('\r');
        }
        if has_nl {
            out.push('\n');
        }
    }
    out
}

fn scrub_single_line_preserve_spaces(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut prev_bearer = false;

    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push_str(&line[start..i]);
            continue;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let tok = &line[start..i];
        if prev_bearer {
            out.push_str("[REDACTED]");
            prev_bearer = false;
            continue;
        }
        if tok.eq_ignore_ascii_case("Bearer") {
            out.push_str(tok);
            prev_bearer = true;
            continue;
        }
        out.push_str(&redact_token_preserve_delimiters(tok));
    }
    out
}

fn redact_token_preserve_delimiters(tok: &str) -> String {
    let trimmed = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | '(' | '}'));
    let prefix_len = tok.find(trimmed).unwrap_or(0);
    let prefix = &tok[..prefix_len];
    let suffix = &tok[prefix_len + trimmed.len()..];
    let replaced = scrub_secret_token(trimmed, false);
    format!("{prefix}{replaced}{suffix}")
}

fn scrub_secret_token(word: &str, scrub_colon_kv: bool) -> String {
    let w_low = word.to_ascii_lowercase();
    if (w_low.starts_with("sk-") && word.len() >= 16)
        || (w_low.starts_with("aiza") && word.len() >= 20)
        || (w_low.starts_with("hf_") && word.len() >= 16)
    {
        return "[REDACTED_API_KEY]".to_string();
    }
    if (w_low.starts_with("ghp_") && word.len() >= 16)
        || (w_low.starts_with("github_pat_") && word.len() >= 20)
        || ((w_low.starts_with("xoxb-")
            || w_low.starts_with("xoxp-")
            || w_low.starts_with("xoxa-"))
            && word.len() >= 16)
        || (w_low.starts_with("ntn_") && word.len() >= 16)
    {
        return "[REDACTED_TOKEN]".to_string();
    }
    if w_low.starts_with("e2b_") && word.len() >= 12 {
        return "[REDACTED_E2B_KEY]".to_string();
    }
    if (w_low.starts_with("http://") || w_low.starts_with("https://")) && word.contains('?') {
        return scrub_url_query_params(word);
    }
    if let Some(eq_pos) = word.find('=') {
        let key = word[..eq_pos].trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
        let kl = key.to_ascii_lowercase();
        if is_sensitive_param_name(&kl) {
            return format!("{key}=[REDACTED]");
        }
    }
    if scrub_colon_kv {
        if let Some(col_pos) = word.find(':') {
            let key = word[..col_pos].trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
            let kl = key.to_ascii_lowercase();
            if is_sensitive_param_name(&kl) && col_pos + 1 < word.len() {
                return format!("{key}:[REDACTED]");
            }
        }
    }
    word.to_string()
}

fn is_sensitive_param_name(kl: &str) -> bool {
    matches!(
        kl,
        "api_key"
            | "apikey"
            | "token"
            | "access_token"
            | "refresh_token"
            | "auth_token"
            | "son_ipc_token"
            | "password"
            | "secret"
            | "client_secret"
            | "hmac"
            | "approval_token"
            | "cookie"
            | "set_cookie"
            | "authorization"
            | "private_key"
    )
}

fn scrub_url_query_params(url_tok: &str) -> String {
    let Some(q_pos) = url_tok.find('?') else {
        return url_tok.to_string();
    };
    let base = &url_tok[..q_pos];
    let query = &url_tok[q_pos + 1..];
    let mut scrubbed = Vec::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            let kl = k.to_ascii_lowercase();
            if is_sensitive_param_name(&kl)
                || matches!(kl.as_str(), "key" | "code")
                || scrub_secret_token(v, false).starts_with("[REDACTED")
            {
                scrubbed.push(format!("{k}=[REDACTED]"));
            } else {
                scrubbed.push(pair.to_string());
            }
        } else {
            scrubbed.push(pair.to_string());
        }
    }
    format!("{base}?{}", scrubbed.join("&"))
}

/// Recursively scrubs sensitive JSON field values without mutating object keys or tool call structure.
pub fn scrub_json_value(val: &serde_json::Value) -> serde_json::Value {
    match val {
        serde_json::Value::String(s) => serde_json::Value::String(scrub_context_untruncated(s)),
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(scrub_json_value).collect())
        }
        serde_json::Value::Object(map) => {
            let mut clean = serde_json::Map::new();
            for (k, v) in map {
                let kl = k.to_ascii_lowercase();
                if matches!(
                    kl.as_str(),
                    "api_key"
                        | "apikey"
                        | "token"
                        | "access_token"
                        | "refresh_token"
                        | "auth_token"
                        | "password"
                        | "secret"
                        | "client_secret"
                        | "authorization"
                        | "private_key"
                ) {
                    clean.insert(
                        k.clone(),
                        serde_json::Value::String("[REDACTED]".to_string()),
                    );
                } else {
                    clean.insert(k.clone(), scrub_json_value(v));
                }
            }
            serde_json::Value::Object(clean)
        }
        other => other.clone(),
    }
}

#[derive(Debug, Default)]
struct BufferState {
    records: VecDeque<DiagnosticRecord>,
    failure_counters: BTreeMap<String, u64>,
    restart_counters: BTreeMap<String, u64>,
}

/// Fail-safe, bounded structured observability ring buffer + rotating JSONL diagnostic sink.
#[derive(Debug)]
pub struct DiagnosticBuffer {
    capacity: usize,
    slow_threshold_ms: f64,
    seq: AtomicU64,
    errors_total: AtomicU64,
    slow_operations_total: AtomicU64,
    recovery_events_total: AtomicU64,
    sink_healthy: AtomicBool,
    log_dir: Mutex<Option<PathBuf>>,
    state: Mutex<BufferState>,
}

impl Default for DiagnosticBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_DIAGNOSTIC_CAPACITY, DEFAULT_SLOW_OP_MS)
    }
}

fn now_epoch_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl DiagnosticBuffer {
    pub fn new(capacity: usize, slow_threshold_ms: f64) -> Self {
        Self {
            capacity: capacity.clamp(32, 5000),
            slow_threshold_ms: slow_threshold_ms.max(10.0),
            seq: AtomicU64::new(0),
            errors_total: AtomicU64::new(0),
            slow_operations_total: AtomicU64::new(0),
            recovery_events_total: AtomicU64::new(0),
            sink_healthy: AtomicBool::new(true),
            log_dir: Mutex::new(None),
            state: Mutex::new(BufferState::default()),
        }
    }

    /// Attach a local logs directory (`logs/diagnostics_v45.jsonl`) fail-safely without crashing if unavailable.
    pub fn attach_log_dir(&self, dir: impl AsRef<Path>) {
        let path = dir.as_ref().to_path_buf();
        match fs::create_dir_all(&path) {
            Ok(()) => {
                *self.log_dir.lock() = Some(path);
                self.sink_healthy.store(true, Ordering::Relaxed);
            }
            Err(_) => {
                self.sink_healthy.store(false, Ordering::Relaxed);
            }
        }
    }

    /// Record a diagnostic event, auto-promoting slow `Operation` events to `SlowOperation` (`Warn`).
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &self,
        severity: DiagnosticSeverity,
        mut category: DiagnosticCategory,
        component: impl Into<String>,
        correlation_id: Option<String>,
        workflow_id: Option<String>,
        routine_id: Option<String>,
        operation: impl Into<String>,
        duration_ms: f64,
        result: impl Into<String>,
        error_class: OperationErrorClass,
        message: impl AsRef<str>,
    ) -> DiagnosticRecord {
        let component_s = component.into();
        let operation_s = operation.into();
        let result_s = result.into();
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;

        // Auto-promote slow normal operations so latency spikes surface in warnings/snapshots.
        if duration_ms >= self.slow_threshold_ms && category == DiagnosticCategory::Operation {
            category = DiagnosticCategory::SlowOperation;
        }

        match category {
            DiagnosticCategory::Error => {
                self.errors_total.fetch_add(1, Ordering::Relaxed);
            }
            DiagnosticCategory::SlowOperation => {
                self.slow_operations_total.fetch_add(1, Ordering::Relaxed);
            }
            DiagnosticCategory::Recovery => {
                self.recovery_events_total.fetch_add(1, Ordering::Relaxed);
            }
            _ => {}
        }

        let rec = DiagnosticRecord {
            seq,
            timestamp_epoch: now_epoch_secs(),
            severity: if category == DiagnosticCategory::SlowOperation
                && severity < DiagnosticSeverity::Warn
            {
                DiagnosticSeverity::Warn
            } else {
                severity
            },
            category,
            component: component_s.clone(),
            correlation_id: correlation_id.map(|s| scrub_sensitive_text(&s)),
            workflow_id,
            routine_id,
            operation: operation_s,
            duration_ms: (duration_ms * 100.0).round() / 100.0,
            result: result_s,
            error_class,
            message: scrub_sensitive_text(message.as_ref()),
        };

        // Lock scope covers only in-memory ring-buffer mutation; file I/O runs after unlock.
        {
            let mut st = self.state.lock();
            if rec.category == DiagnosticCategory::Error
                || matches!(
                    rec.severity,
                    DiagnosticSeverity::Error | DiagnosticSeverity::Critical
                )
            {
                *st.failure_counters.entry(component_s).or_insert(0) += 1;
            }
            if st.records.len() >= self.capacity {
                st.records.pop_front();
            }
            st.records.push_back(rec.clone());
        }

        self.try_append_log(&rec);
        rec
    }

    pub fn increment_restart(&self, component: impl Into<String>) -> u64 {
        let mut st = self.state.lock();
        let c = st.restart_counters.entry(component.into()).or_insert(0);
        *c += 1;
        *c
    }

    // Best-effort append to `diagnostics_v45.jsonl` with simple 5 MiB single-backup rotation.
    fn try_append_log(&self, rec: &DiagnosticRecord) {
        let dir_opt = self.log_dir.lock().clone();
        let Some(dir) = dir_opt else {
            return;
        };
        let path = dir.join("diagnostics_v45.jsonl");
        if let Ok(meta) = fs::metadata(&path) {
            if meta.len() >= 5 * 1024 * 1024 {
                let rotated = dir.join("diagnostics_v45.1.jsonl");
                let _ = fs::remove_file(&rotated);
                let _ = fs::rename(&path, &rotated);
            }
        }
        let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) else {
            self.sink_healthy.store(false, Ordering::Relaxed);
            return;
        };
        if let Ok(line) = serde_json::to_string(rec) {
            if writeln!(f, "{line}").is_err() {
                self.sink_healthy.store(false, Ordering::Relaxed);
                return;
            }
            self.sink_healthy.store(true, Ordering::Relaxed);
        }
    }

    /// Return up to `limit` newest-first records matching optional category/component filters.
    pub fn snapshot(
        &self,
        limit: usize,
        category_filter: Option<DiagnosticCategory>,
        component_filter: Option<&str>,
    ) -> DiagnosticsSnapshot {
        let st = self.state.lock();
        let filtered: Vec<DiagnosticRecord> = st
            .records
            .iter()
            .rev()
            .filter(|r| category_filter.is_none_or(|c| r.category == c))
            .filter(|r| component_filter.is_none_or(|comp| r.component == comp))
            .take(limit.clamp(1, 500))
            .cloned()
            .collect();

        DiagnosticsSnapshot {
            total_recorded: self.seq.load(Ordering::Relaxed),
            buffered_count: st.records.len(),
            errors_total: self.errors_total.load(Ordering::Relaxed),
            slow_operations_total: self.slow_operations_total.load(Ordering::Relaxed),
            recovery_events_total: self.recovery_events_total.load(Ordering::Relaxed),
            sink_healthy: self.sink_healthy.load(Ordering::Relaxed),
            failure_counters: st.failure_counters.clone(),
            restart_counters: st.restart_counters.clone(),
            records: filtered,
        }
    }

    pub fn clear_records(&self) {
        self.state.lock().records.clear();
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn redacts_secrets_caps_buffer_and_survives_bad_log_path() {
        let scrubbed = scrub_sensitive_text(
            "Auth failed with Bearer supersecrettoken123 api_key=abc12345 sk-1234567890abcdef1234",
        );
        assert!(!scrubbed.contains("supersecrettoken123"));
        assert!(!scrubbed.contains("abc12345"));
        assert!(!scrubbed.contains("1234567890abcdef"));
        assert!(scrubbed.contains("[REDACTED]"));

        let modern = scrub_sensitive_text(
            "slack xoxb-1234567890123456 pat github_pat_1234567890abcdef1234 notion ntn_1234567890abcdef \
             url https://generativelanguage.googleapis.com/v1beta/models?key=AIzaSySecret1234567890123456&code=oauth_code_999 status code=200",
        );
        assert!(!modern.contains("xoxb-123456"));
        assert!(!modern.contains("github_pat_123456"));
        assert!(!modern.contains("ntn_123456"));
        assert!(!modern.contains("AIzaSySecret"));
        assert!(!modern.contains("oauth_code_999"));
        assert!(modern.contains("code=200"));

        let buf = DiagnosticBuffer::new(32, 100.0);
        // Must never panic on non-existent drive/null-like path or repeated records
        buf.attach_log_dir("NUL:\\nonexistent\\invalid_dir_xyz");
        for i in 0..40 {
            buf.record(
                DiagnosticSeverity::Info,
                DiagnosticCategory::Operation,
                "ollama",
                Some("corr-1".to_string()),
                None,
                None,
                "chat",
                if i == 0 { 250.0 } else { 10.0 },
                "ok",
                OperationErrorClass::None,
                "ok",
            );
        }
        let snap = buf.snapshot(50, None, None);
        assert_eq!(snap.total_recorded, 40);
        assert_eq!(snap.buffered_count, 32);
        assert_eq!(snap.slow_operations_total, 1);
    }
}
