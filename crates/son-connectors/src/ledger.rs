//! Profile-scoped connector write execution & idempotency ledger (`SON V5.1 Phase 4`).
//!
//! Prevents duplicate mutating external calls (`conn.github.create_issue`,
//! `conn.google_calendar.create_event`) on retries/replays, binds executions to verified
//! `(profile_id, connector_id, account_label, operation, target, args_hash, approval_id)`,
//! and blocks automatic unsafe retries after ambiguous timeout/network failures (`Uncertain`).

use crate::oauth::ConnectorError;
use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use son_security::canonical_args_hash;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_LEDGER_ENTRIES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerStatus {
    Pending,
    Succeeded,
    Failed,
    Uncertain,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionLedgerEntry {
    pub idempotency_key: String,
    pub profile_id: String,
    pub connector_id: String,
    pub account_label: String,
    pub operation: String,
    pub target: String,
    pub args_hash: String,
    pub approval_id: Option<String>,
    pub status: LedgerStatus,
    pub result_data: Option<Value>,
    pub error: Option<String>,
    pub created_utc: String,
    pub updated_utc: String,
}

#[derive(Debug)]
pub enum LedgerPreflight {
    Proceed { idempotency_key: String },
    DuplicateSucceeded { entry: Box<ExecutionLedgerEntry> },
}

#[derive(Debug)]
pub struct ConnectorExecutionLedger {
    path: PathBuf,
    entries: Mutex<Vec<ExecutionLedgerEntry>>,
}

impl ConnectorExecutionLedger {
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let entries = if path.is_file() {
            fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<Vec<ExecutionLedgerEntry>>(&s).ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Self {
            path,
            entries: Mutex::new(entries),
        }
    }

    pub fn list_recent(&self, limit: usize) -> Vec<ExecutionLedgerEntry> {
        let g = self.entries.lock();
        g.iter().rev().take(limit).cloned().collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn preflight_mutation(
        &self,
        profile_id: &str,
        connector_id: &str,
        account_label: &str,
        operation: &str,
        target: &str,
        args: &Value,
        approval_id: Option<&str>,
    ) -> Result<LedgerPreflight, ConnectorError> {
        let mut clean_args = args.clone();
        if let Some(obj) = clean_args.as_object_mut() {
            obj.remove("_approval_id");
            obj.remove("_bound_profile_id");
            obj.remove("_bound_connector_id");
            obj.remove("_bound_account_label");
            obj.remove("idempotency_key");
        }
        let args_hash = canonical_args_hash(&clean_args);
        let explicit_key = args
            .get("idempotency_key")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let key = if let Some(k) = explicit_key {
            let mut h = Sha256::new();
            h.update(profile_id.as_bytes());
            h.update(b"|");
            h.update(connector_id.as_bytes());
            h.update(b"|");
            h.update(account_label.as_bytes());
            h.update(b"|");
            h.update(operation.as_bytes());
            h.update(b"|");
            h.update(target.as_bytes());
            h.update(b"|");
            h.update(args_hash.as_bytes());
            h.update(b"|");
            h.update(k.as_bytes());
            bytes_hex(h.finalize().as_slice())
        } else {
            let mut h = Sha256::new();
            h.update(profile_id.as_bytes());
            h.update(b"|");
            h.update(connector_id.as_bytes());
            h.update(b"|");
            h.update(account_label.as_bytes());
            h.update(b"|");
            h.update(operation.as_bytes());
            h.update(b"|");
            h.update(target.as_bytes());
            h.update(b"|");
            h.update(args_hash.as_bytes());
            if let Some(aid) = approval_id {
                h.update(b"|");
                h.update(aid.as_bytes());
            }
            bytes_hex(h.finalize().as_slice())
        };

        let mut g = self.entries.lock();

        if let Some(aid) = approval_id {
            if let Some(prior_with_aid) = g
                .iter()
                .find(|e| e.approval_id.as_deref() == Some(aid))
                .cloned()
            {
                if prior_with_aid.connector_id != connector_id
                    || prior_with_aid.operation != operation
                    || prior_with_aid.target != target
                    || prior_with_aid.args_hash != args_hash
                    || prior_with_aid.profile_id != profile_id
                    || prior_with_aid.account_label != account_label
                {
                    return Err(ConnectorError::OAuthError(
                        connector_id.to_string(),
                        "Approval ticket does not match bound profile/account/target/arguments."
                            .to_string(),
                    ));
                }
                if prior_with_aid.status == LedgerStatus::Succeeded {
                    return Ok(LedgerPreflight::DuplicateSucceeded {
                        entry: Box::new(prior_with_aid),
                    });
                }
                if matches!(
                    prior_with_aid.status,
                    LedgerStatus::Uncertain | LedgerStatus::Pending
                ) {
                    return Err(ConnectorError::ApiError {
                        connector: connector_id.to_string(),
                        status: 409,
                        message: "Execution outcome uncertain or still pending for this approval; automatic retry blocked to prevent duplicates.".to_string(),
                    });
                }
            }
        }

        if let Some(existing) = g.iter().rfind(|e| e.idempotency_key == key).cloned() {
            match existing.status {
                LedgerStatus::Succeeded => {
                    return Ok(LedgerPreflight::DuplicateSucceeded {
                        entry: Box::new(existing),
                    });
                }
                LedgerStatus::Uncertain | LedgerStatus::Pending => {
                    return Err(ConnectorError::ApiError {
                        connector: connector_id.to_string(),
                        status: 409,
                        message: format!(
                            "Previous write '{operation}' on '{target}' has uncertain/pending outcome; automatic retry blocked to avoid duplicates."
                        ),
                    });
                }
                LedgerStatus::Failed => {}
            }
        }

        let now = Utc::now().to_rfc3339();
        g.push(ExecutionLedgerEntry {
            idempotency_key: key.clone(),
            profile_id: profile_id.to_string(),
            connector_id: connector_id.to_string(),
            account_label: account_label.to_string(),
            operation: operation.to_string(),
            target: target.to_string(),
            args_hash,
            approval_id: approval_id.map(str::to_string),
            status: LedgerStatus::Pending,
            result_data: None,
            error: None,
            created_utc: now.clone(),
            updated_utc: now,
        });
        if g.len() > MAX_LEDGER_ENTRIES {
            let excess = g.len() - MAX_LEDGER_ENTRIES;
            g.drain(..excess);
        }
        persist_ledger(&self.path, &g);
        Ok(LedgerPreflight::Proceed {
            idempotency_key: key,
        })
    }

    pub fn mark_outcome(
        &self,
        idempotency_key: &str,
        status: LedgerStatus,
        result_data: Option<Value>,
        error: Option<String>,
    ) {
        let mut g = self.entries.lock();
        if let Some(entry) = g.iter_mut().rfind(|e| e.idempotency_key == idempotency_key) {
            entry.status = status;
            entry.result_data = result_data;
            entry.error = error;
            entry.updated_utc = Utc::now().to_rfc3339();
        }
        persist_ledger(&self.path, &g);
    }
}

pub fn canonical_json_sha256(val: &Value) -> String {
    canonical_args_hash(val)
}

fn bytes_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn persist_ledger(path: &Path, entries: &[ExecutionLedgerEntry]) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(entries) {
        let _ = fs::write(path, json);
    }
}
