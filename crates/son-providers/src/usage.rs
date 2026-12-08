//! Provider usage, token accounting, budget enforcement, and verifiable pricing (`Phase 12`).
//!
//! Never fabricates token counts or cost numbers: when a provider omits usage metadata or has
//! unknown pricing, fields remain `usage_available = false` / `estimated_cost_usd = None`.

use crate::provider::ProviderError;
use crate::types::{ProviderConfig, ProviderKind, TokenUsage, UnifiedChatRequest};
use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// Static reference pricing metadata snapshot date (`2026-12-01`). Local models always cost $0.
pub const PRICING_CATALOG_UPDATED_AT: &str = "2026-12-01";

/// Returns verifiable per-1M token USD `(input_usd, output_usd, updated_at)` strictly when known.
pub fn reference_model_pricing(
    kind: ProviderKind,
    model_id: &str,
) -> Option<(f64, f64, &'static str)> {
    if kind.is_inherently_local() {
        return Some((0.0, 0.0, PRICING_CATALOG_UPDATED_AT));
    }
    let m = model_id.to_ascii_lowercase();
    match kind {
        ProviderKind::OpenAi => {
            if m.contains("gpt-4o-mini") {
                Some((0.15, 0.60, PRICING_CATALOG_UPDATED_AT))
            } else if m.contains("gpt-4o") {
                Some((2.50, 10.00, PRICING_CATALOG_UPDATED_AT))
            } else if m.contains("gpt-4.1-mini") {
                Some((0.40, 1.60, PRICING_CATALOG_UPDATED_AT))
            } else if m.contains("gpt-4.1") {
                Some((2.00, 8.00, PRICING_CATALOG_UPDATED_AT))
            } else {
                None
            }
        }
        ProviderKind::Anthropic => {
            if m.contains("haiku") {
                Some((0.80, 4.00, PRICING_CATALOG_UPDATED_AT))
            } else if m.contains("sonnet") {
                Some((3.00, 15.00, PRICING_CATALOG_UPDATED_AT))
            } else if m.contains("opus") {
                Some((15.00, 75.00, PRICING_CATALOG_UPDATED_AT))
            } else {
                None
            }
        }
        ProviderKind::Gemini => {
            if m.contains("flash") {
                Some((0.10, 0.40, PRICING_CATALOG_UPDATED_AT))
            } else if m.contains("pro") {
                Some((1.25, 5.00, PRICING_CATALOG_UPDATED_AT))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Computes cost strictly when both token usage AND verified reference pricing exist.
pub fn compute_verified_cost_usd(
    kind: ProviderKind,
    model_id: &str,
    usage: &TokenUsage,
) -> (Option<f64>, Option<String>) {
    let Some((in_rate, out_rate, updated)) = reference_model_pricing(kind, model_id) else {
        return (None, None);
    };
    if kind.is_inherently_local() {
        return (Some(0.0), Some(updated.to_string()));
    }
    let (Some(in_toks), Some(out_toks)) = (usage.input_tokens, usage.output_tokens) else {
        return (None, Some(updated.to_string()));
    };
    let cost =
        (in_toks as f64 / 1_000_000.0) * in_rate + (out_toks as f64 / 1_000_000.0) * out_rate;
    (
        Some((cost * 1_000_000.0).round() / 1_000_000.0),
        Some(updated.to_string()),
    )
}

/// Per-provider persisted usage totals.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProviderUsageStats {
    pub provider_id: String,
    pub request_count: u64,
    pub error_count: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub estimated_cost_usd: f64,
    pub last_latency_ms: f64,
    pub last_success_utc: Option<String>,
    pub last_error: Option<String>,
    pub daily_date: String,
    pub daily_tokens: u64,
    pub daily_cost_usd: f64,
    pub monthly_ym: String,
    pub monthly_cost_usd: f64,
    #[serde(skip)]
    pub session_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct UsageLedgerSnapshot {
    pub providers: BTreeMap<String, ProviderUsageStats>,
    pub pricing_catalog_updated_at: String,
}

/// Thread-safe persistent usage & budget enforcer per user profile.
#[derive(Debug)]
pub struct UsageTracker {
    ledger_path: PathBuf,
    ledger: Mutex<UsageLedgerSnapshot>,
}

impl UsageTracker {
    pub fn open(ledger_path: impl Into<PathBuf>) -> Self {
        let path = ledger_path.into();
        let mut snap = if path.is_file() {
            fs::read_to_string(&path)
                .ok()
                .and_then(|raw| serde_json::from_str::<UsageLedgerSnapshot>(&raw).ok())
                .unwrap_or_default()
        } else {
            UsageLedgerSnapshot::default()
        };
        snap.pricing_catalog_updated_at = PRICING_CATALOG_UPDATED_AT.to_string();
        Self {
            ledger_path: path,
            ledger: Mutex::new(snap),
        }
    }

    /// Checks daily/monthly USD and token limits cleanly BEFORE calling external APIs.
    pub fn check_budget(&self, cfg: &ProviderConfig) -> Result<(), ProviderError> {
        let now = Utc::now();
        let today = now.format("%Y-%m-%d").to_string();
        let ym = now.format("%Y-%m").to_string();
        let mut guard = self.ledger.lock();
        let entry = guard
            .providers
            .entry(cfg.provider_id.clone())
            .or_insert_with(|| ProviderUsageStats {
                provider_id: cfg.provider_id.clone(),
                ..Default::default()
            });
        roll_windows(entry, &today, &ym);

        if let Some(tok_limit) = cfg.daily_token_limit {
            if entry.daily_tokens >= tok_limit {
                return Err(ProviderError::BudgetExceeded {
                    provider: cfg.provider_id.clone(),
                    reason: format!("Daily token limit ({tok_limit}) reached"),
                });
            }
        }
        if let Some(daily_usd) = cfg.daily_budget_usd {
            if entry.daily_cost_usd >= daily_usd {
                return Err(ProviderError::BudgetExceeded {
                    provider: cfg.provider_id.clone(),
                    reason: format!("Daily USD budget (${daily_usd:.4}) reached"),
                });
            }
        }
        if let Some(monthly_usd) = cfg.monthly_budget_usd {
            if entry.monthly_cost_usd >= monthly_usd {
                return Err(ProviderError::BudgetExceeded {
                    provider: cfg.provider_id.clone(),
                    reason: format!("Monthly USD budget (${monthly_usd:.4}) reached"),
                });
            }
        }
        if let Some(sess_usd) = cfg.session_budget_usd {
            if entry.session_cost_usd >= sess_usd {
                return Err(ProviderError::BudgetExceeded {
                    provider: cfg.provider_id.clone(),
                    reason: format!("Session USD budget (${sess_usd:.4}) reached"),
                });
            }
        }
        Ok(())
    }

    /// Validates both cumulative (session/daily/monthly) and per-request limits before calling APIs.
    pub fn check_request_budget(
        &self,
        cfg: &ProviderConfig,
        req: &UnifiedChatRequest,
    ) -> Result<(), ProviderError> {
        self.check_budget(cfg)?;
        if let Some(cap) = cfg.per_request_max_tokens {
            if let Some(req_max) = req.max_tokens {
                if req_max > cap {
                    return Err(ProviderError::BudgetExceeded {
                        provider: cfg.provider_id.clone(),
                        reason: format!(
                            "Requested max_tokens ({req_max}) exceeds per_request_max_tokens ({cap})"
                        ),
                    });
                }
            }
            let approx_in: usize = req.messages.iter().map(|m| m.content.len() / 4 + 1).sum();
            if approx_in > cap as usize {
                return Err(ProviderError::BudgetExceeded {
                    provider: cfg.provider_id.clone(),
                    reason: format!(
                        "Estimated prompt tokens (~{approx_in}) exceed per_request_max_tokens ({cap})"
                    ),
                });
            }
        }
        Ok(())
    }

    pub fn record_success(
        &self,
        provider_id: &str,
        usage: &TokenUsage,
        cost_usd: Option<f64>,
        latency_ms: f64,
    ) {
        let now = Utc::now();
        let today = now.format("%Y-%m-%d").to_string();
        let ym = now.format("%Y-%m").to_string();
        let mut guard = self.ledger.lock();
        let entry = guard
            .providers
            .entry(provider_id.to_string())
            .or_insert_with(|| ProviderUsageStats {
                provider_id: provider_id.to_string(),
                ..Default::default()
            });
        roll_windows(entry, &today, &ym);
        entry.request_count += 1;
        entry.last_latency_ms = (latency_ms * 100.0).round() / 100.0;
        entry.last_success_utc = Some(now.to_rfc3339());
        entry.last_error = None;
        let in_t = usage.input_tokens.unwrap_or(0);
        let out_t = usage.output_tokens.unwrap_or(0);
        let cache_t = usage.cached_tokens.unwrap_or(0);
        entry.input_tokens += in_t;
        entry.output_tokens += out_t;
        entry.cached_tokens += cache_t;
        entry.daily_tokens += in_t + out_t;
        if let Some(c) = cost_usd {
            entry.estimated_cost_usd += c;
            entry.daily_cost_usd += c;
            entry.monthly_cost_usd += c;
            entry.session_cost_usd += c;
        }
        persist_ledger(&self.ledger_path, &guard);
    }

    pub fn record_error(&self, provider_id: &str, err_msg: &str) {
        let now = Utc::now();
        let today = now.format("%Y-%m-%d").to_string();
        let ym = now.format("%Y-%m").to_string();
        let mut guard = self.ledger.lock();
        let entry = guard
            .providers
            .entry(provider_id.to_string())
            .or_insert_with(|| ProviderUsageStats {
                provider_id: provider_id.to_string(),
                ..Default::default()
            });
        roll_windows(entry, &today, &ym);
        entry.request_count += 1;
        entry.error_count += 1;
        entry.last_error = Some(son_telemetry::scrub_sensitive_text(err_msg));
        persist_ledger(&self.ledger_path, &guard);
    }

    pub fn snapshot(&self) -> UsageLedgerSnapshot {
        self.ledger.lock().clone()
    }
}

fn roll_windows(entry: &mut ProviderUsageStats, today: &str, ym: &str) {
    if entry.daily_date != today {
        entry.daily_date = today.to_string();
        entry.daily_tokens = 0;
        entry.daily_cost_usd = 0.0;
    }
    if entry.monthly_ym != ym {
        entry.monthly_ym = ym.to_string();
        entry.monthly_cost_usd = 0.0;
    }
}

fn persist_ledger(path: &PathBuf, snap: &UsageLedgerSnapshot) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(snap) {
        let _ = fs::write(path, json);
    }
}
