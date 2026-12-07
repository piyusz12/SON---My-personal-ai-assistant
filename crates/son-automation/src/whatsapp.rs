//! Privacy-first WhatsApp Click-to-Chat draft preparation and user-confirmed opening (`WhatsAppService`).
//!
//! # Role in SON
//! Resolves contacts from `StructuredMemory` (or fallback JSON contacts), constructs a strict
//! `https://wa.me/<7-15 digits>?text=<encoded>` draft URL, holds it in memory behind an explicit
//! TTL (`DraftStatus::AwaitingConfirmation`), and opens it via `NativeProcessManager` ONLY after
//! the user explicitly confirms the matching `draft_id`.
//!
//! # Security Invariants
//! - Never auto-sends messages and never automates WhatsApp Web UI without confirmation.
//! - `validate_url` enforces `https` scheme, exact host `wa.me`, and a 7-15 ASCII digit path so
//!   malicious schemes or arbitrary hosts can never be launched.
//! - Drafts expire automatically after `ttl` and require an exact `draft_id` match on confirmation.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use son_memory::{StructuredMemory, WhatsAppContactRecord};
use son_windows::NativeProcessManager;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use url::{form_urlencoded, Url};
use uuid::Uuid;

/// Errors returned during WhatsApp contact resolution, URL construction, or draft confirmation.
#[derive(Debug, Error)]
pub enum WhatsAppError {
    #[error("Contact '{0}' not found")]
    ContactNotFound(String),

    #[error("Invalid phone number '{0}': must be 7-15 digits")]
    InvalidPhoneNumber(String),

    #[error("Draft message cannot be empty")]
    EmptyMessage,

    #[error("Draft invalid state or expired: {0}")]
    InvalidState(String),

    #[error("URL violated WhatsApp Click-to-Chat allowlist")]
    ForbiddenUrl,
}

/// Lifecycle state of an in-memory WhatsApp Click-to-Chat draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftStatus {
    DraftCreated,
    AwaitingConfirmation,
    Confirmed,
    DraftOpened,
    Cancelled,
    Expired,
}

/// Prepared WhatsApp Click-to-Chat draft awaiting explicit user confirmation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhatsAppDraft {
    pub draft_id: String,
    pub contact_name: String,
    pub phone_digits: String,
    pub message: String,
    pub click_to_chat_url: String,
    pub status: DraftStatus,
}

struct DraftEntry {
    draft: WhatsAppDraft,
    created_at: Instant,
    ttl: Duration,
}

#[derive(Debug, Clone, Deserialize)]
struct JsonContactSeed {
    id: String,
    display_name: String,
    phone_number: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    notes: String,
}

/// Privacy-first WhatsApp Click-to-Chat draft service (`https://wa.me/<digits>?text=...`).
/// Never auto-sends: requires explicit confirmation before opening prefilled draft URL.
pub struct WhatsAppService {
    memory: Arc<StructuredMemory>,
    fallback_contacts: Vec<JsonContactSeed>,
    active_draft: Mutex<Option<DraftEntry>>,
}

impl std::fmt::Debug for WhatsAppService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WhatsAppService")
            .field("fallback_contacts", &self.fallback_contacts.len())
            .finish()
    }
}

impl WhatsAppService {
    /// Create a service backed by `StructuredMemory` and an optional fallback JSON contact seed file.
    pub fn new(memory: Arc<StructuredMemory>, contacts_json_path: Option<&Path>) -> Self {
        let fallback_contacts = contacts_json_path
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<Vec<JsonContactSeed>>(&s).ok())
            .unwrap_or_default();
        Self {
            memory,
            fallback_contacts,
            active_draft: Mutex::new(None),
        }
    }

    /// Strip non-digit phone characters, URL-encode `message`, and verify against the `wa.me` allowlist.
    pub fn build_click_to_chat_url(phone: &str, message: &str) -> Result<String, WhatsAppError> {
        let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
        if !(7..=15).contains(&digits.len()) {
            return Err(WhatsAppError::InvalidPhoneNumber(phone.to_string()));
        }
        let clean_msg = message.trim();
        if clean_msg.is_empty() {
            return Err(WhatsAppError::EmptyMessage);
        }
        let encoded: String = form_urlencoded::byte_serialize(clean_msg.as_bytes()).collect();
        let url_str = format!("https://wa.me/{digits}?text={encoded}");
        if !Self::validate_url(&url_str) {
            return Err(WhatsAppError::ForbiddenUrl);
        }
        Ok(url_str)
    }

    /// Verify `raw_url` is strictly `https://wa.me/<7..=15 digits>`.
    pub fn validate_url(raw_url: &str) -> bool {
        let Ok(parsed) = Url::parse(raw_url) else {
            return false;
        };
        if parsed.scheme() != "https" || parsed.host_str() != Some("wa.me") {
            return false;
        }
        let path_digits = parsed.path().trim_start_matches('/');
        (7..=15).contains(&path_digits.len()) && path_digits.chars().all(|c| c.is_ascii_digit())
    }

    /// Resolve a contact by exact display-name/alias match first, then substring match.
    pub fn resolve_contact(&self, query: &str) -> Result<WhatsAppContactRecord, WhatsAppError> {
        let needle = query.trim().to_ascii_lowercase();
        let mut candidates = self.memory.list_whatsapp_contacts().unwrap_or_default();
        if candidates.is_empty() {
            for c in &self.fallback_contacts {
                candidates.push(WhatsAppContactRecord {
                    id: c.id.clone(),
                    display_name: c.display_name.clone(),
                    phone_number: c.phone_number.clone(),
                    aliases: c.aliases.clone(),
                    notes: c.notes.clone(),
                    created_at: String::new(),
                    updated_at: String::new(),
                });
            }
        }

        for c in &candidates {
            if c.display_name.to_ascii_lowercase() == needle
                || c.aliases.iter().any(|a| a.to_ascii_lowercase() == needle)
            {
                return Ok(c.clone());
            }
        }
        for c in candidates {
            if c.display_name.to_ascii_lowercase().contains(&needle)
                || c.aliases
                    .iter()
                    .any(|a| a.to_ascii_lowercase().contains(&needle))
            {
                return Ok(c);
            }
        }
        Err(WhatsAppError::ContactNotFound(query.to_string()))
    }

    /// Stage a new `AwaitingConfirmation` draft with a bounded TTL (`>= 15s`) without launching any browser/app.
    pub fn create_draft(
        &self,
        contact_query: &str,
        message: &str,
        ttl_secs: u64,
    ) -> Result<WhatsAppDraft, WhatsAppError> {
        let contact = self.resolve_contact(contact_query)?;
        let url = Self::build_click_to_chat_url(&contact.phone_number, message)?;
        let digits: String = contact
            .phone_number
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        let draft = WhatsAppDraft {
            draft_id: Uuid::new_v4().simple().to_string(),
            contact_name: contact.display_name,
            phone_digits: digits,
            message: message.trim().to_string(),
            click_to_chat_url: url,
            status: DraftStatus::AwaitingConfirmation,
        };
        *self.active_draft.lock() = Some(DraftEntry {
            draft: draft.clone(),
            created_at: Instant::now(),
            ttl: Duration::from_secs(ttl_secs.max(15)),
        });
        Ok(draft)
    }

    /// Verify TTL, `draft_id`, state, and `wa.me` allowlist before opening the prefilled draft URL.
    pub fn confirm_and_open(&self, draft_id: &str) -> Result<WhatsAppDraft, WhatsAppError> {
        let mut guard = self.active_draft.lock();
        let entry = guard
            .as_mut()
            .ok_or_else(|| WhatsAppError::InvalidState("No active draft".to_string()))?;
        if entry.created_at.elapsed() > entry.ttl {
            entry.draft.status = DraftStatus::Expired;
            return Err(WhatsAppError::InvalidState("Draft expired".to_string()));
        }
        if entry.draft.draft_id != draft_id {
            return Err(WhatsAppError::InvalidState("Draft ID mismatch".to_string()));
        }
        if entry.draft.status != DraftStatus::AwaitingConfirmation {
            return Err(WhatsAppError::InvalidState(
                "Draft is not awaiting confirmation".to_string(),
            ));
        }
        if !Self::validate_url(&entry.draft.click_to_chat_url) {
            return Err(WhatsAppError::ForbiddenUrl);
        }
        entry.draft.status = DraftStatus::Confirmed;
        NativeProcessManager::open_approved_url(&entry.draft.click_to_chat_url)
            .map_err(|e| WhatsAppError::InvalidState(e.to_string()))?;
        entry.draft.status = DraftStatus::DraftOpened;
        Ok(entry.draft.clone())
    }

    /// Cancel the currently staged draft, if any.
    pub fn cancel_active(&self) -> Option<WhatsAppDraft> {
        let mut guard = self.active_draft.lock();
        if let Some(ref mut entry) = *guard {
            entry.draft.status = DraftStatus::Cancelled;
            return Some(entry.draft.clone());
        }
        None
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn enforces_whatsapp_url_allowlist_and_confirmation_flow() {
        let url = WhatsAppService::build_click_to_chat_url("+91 98765-41234", "Hi Dad!").unwrap();
        assert!(url.starts_with("https://wa.me/919876541234?text="));
        assert!(WhatsAppService::validate_url(&url));
        assert!(!WhatsAppService::validate_url("javascript:alert(1)"));
        assert!(!WhatsAppService::validate_url(
            "https://evil.com/919876541234"
        ));

        let dir = tempfile::tempdir().unwrap();
        let mem = Arc::new(StructuredMemory::open(dir.path().join("s.db")).unwrap());
        mem.upsert_whatsapp_contact(&WhatsAppContactRecord {
            id: "c1".to_string(),
            display_name: "Rahul".to_string(),
            phone_number: "+919876541234".to_string(),
            aliases: vec!["bro".to_string()],
            notes: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        })
        .unwrap();

        let wa = WhatsAppService::new(mem, None);
        let draft = wa.create_draft("bro", "See you at 6", 60).unwrap();
        assert_eq!(draft.status, DraftStatus::AwaitingConfirmation);
        assert_eq!(draft.contact_name, "Rahul");
        // Mismatched draft ID fails closed
        assert!(wa.confirm_and_open("wrong_id").is_err());
        let cancelled = wa.cancel_active().unwrap();
        assert_eq!(cancelled.status, DraftStatus::Cancelled);
    }
}
