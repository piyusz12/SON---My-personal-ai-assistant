//! Persistent isolated Chromium profiles and DPAPI-backed origin-bound Credential Broker (`son-browser`).
//!
//! Security invariant:
//! - Secrets live exclusively inside `DpapiSecretVault` (`browser_secrets.dpapi`).
//! - `BrowserCredentialBroker::resolve_secret_for_origin` enforces exact origin/scheme match
//!   and explicit operator confirmation before returning a secret strictly across the in-memory
//!   CDP injection boundary; LLM prompts, tool responses, and audit logs receive only redacted
//!   placeholders.

use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use son_windows::{DpapiSecretVault, WinJobObject};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use url::Url;

/// Metadata record describing one named persistent Chromium profile directory under SON control.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersistentBrowserProfileRecord {
    pub profile_name: String,
    pub display_name: String,
    pub owner_profile_id: String,
    pub directory: String,
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    pub created_at: String,
    pub last_used_at: String,
}

/// Persistent registry tracking dedicated isolated browser profile directories on disk.
#[derive(Debug)]
pub struct PersistentProfileRegistry {
    index_path: PathBuf,
    profiles_dir: PathBuf,
    lock: Mutex<()>,
}

impl PersistentProfileRegistry {
    pub fn open(data_dir: &Path) -> Self {
        let profiles_dir = data_dir.join("browser_profiles").join("persistent");
        let _ = fs::create_dir_all(&profiles_dir);
        Self {
            index_path: data_dir
                .join("browser_profiles")
                .join("persistent_registry.json"),
            profiles_dir,
            lock: Mutex::new(()),
        }
    }

    pub fn sanitize_segment(raw: &str) -> String {
        let s: String = raw
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(48)
            .collect();
        if s.is_empty() {
            "default".to_string()
        } else {
            s
        }
    }

    fn load_map(&self) -> BTreeMap<String, PersistentBrowserProfileRecord> {
        if !self.index_path.is_file() {
            return BTreeMap::new();
        }
        fs::read_to_string(&self.index_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_map(&self, map: &BTreeMap<String, PersistentBrowserProfileRecord>) -> Result<(), String> {
        if let Some(parent) = self.index_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
        fs::write(&self.index_path, body).map_err(|e| e.to_string())
    }

    pub fn register_or_touch(
        &self,
        profile_name: &str,
        owner_profile_id: &str,
        display_name: Option<&str>,
        allowed_domains: &[String],
    ) -> Result<PersistentBrowserProfileRecord, String> {
        let _g = self.lock.lock();
        let clean = Self::sanitize_segment(profile_name);
        let dir = self.profiles_dir.join(&clean);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut map = self.load_map();
        let now = Utc::now().to_rfc3339();
        let rec = if let Some(mut existing) = map.get(&clean).cloned() {
            existing.last_used_at = now;
            if let Some(dn) = display_name.filter(|s| !s.trim().is_empty()) {
                existing.display_name = dn.trim().to_string();
            }
            if !allowed_domains.is_empty() {
                existing.allowed_domains = allowed_domains.to_vec();
            }
            existing
        } else {
            PersistentBrowserProfileRecord {
                profile_name: clean.clone(),
                display_name: display_name
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&clean)
                    .to_string(),
                owner_profile_id: owner_profile_id.to_string(),
                directory: dir.display().to_string(),
                allowed_domains: allowed_domains.to_vec(),
                created_at: now.clone(),
                last_used_at: now,
            }
        };
        map.insert(clean, rec.clone());
        self.save_map(&map)?;
        Ok(rec)
    }

    pub fn list(&self) -> Vec<PersistentBrowserProfileRecord> {
        let _g = self.lock.lock();
        self.load_map().into_values().collect()
    }
}

fn default_true() -> bool {
    true
}

/// Non-secret metadata binding a logical credential handle to an authorized web origin.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowserCredentialBinding {
    pub binding_id: String,
    pub label: String,
    pub origin_host: String,
    pub username_hint: String,
    #[serde(default = "default_true")]
    pub require_https: bool,
    pub created_at: String,
}

/// DPAPI-encrypted Credential Broker injecting login secrets directly into CDP forms without LLM exposure.
#[derive(Debug)]
pub struct BrowserCredentialBroker {
    bindings_path: PathBuf,
    vault: DpapiSecretVault,
    lock: Mutex<()>,
}

impl BrowserCredentialBroker {
    pub fn open(data_dir: &Path) -> Self {
        let base = data_dir.join("browser_profiles");
        let _ = fs::create_dir_all(&base);
        Self {
            bindings_path: base.join("credential_bindings.json"),
            vault: DpapiSecretVault::open(base.join("browser_secrets.dpapi"), "son_browser_broker"),
            lock: Mutex::new(()),
        }
    }

    fn load_bindings(&self) -> BTreeMap<String, BrowserCredentialBinding> {
        if !self.bindings_path.is_file() {
            return BTreeMap::new();
        }
        fs::read_to_string(&self.bindings_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_bindings(&self, map: &BTreeMap<String, BrowserCredentialBinding>) -> Result<(), String> {
        let body = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
        fs::write(&self.bindings_path, body).map_err(|e| e.to_string())
    }

    /// Store or update a DPAPI-protected credential bound strictly to `origin_host`.
    pub fn store_binding(
        &self,
        binding_id: &str,
        label: &str,
        origin_host: &str,
        username_hint: &str,
        secret_value: &str,
        require_https: bool,
    ) -> Result<BrowserCredentialBinding, String> {
        let host = origin_host.trim().to_ascii_lowercase();
        if binding_id.trim().is_empty() || host.is_empty() || secret_value.is_empty() {
            return Err("binding_id, origin_host, and non-empty secret_value are required.".to_string());
        }
        let _g = self.lock.lock();
        self.vault
            .set_secret(binding_id.trim(), secret_value)
            .map_err(|e| format!("DPAPI credential store failed: {e}"))?;
        let mut map = self.load_bindings();
        let rec = BrowserCredentialBinding {
            binding_id: binding_id.trim().to_string(),
            label: label.trim().to_string(),
            origin_host: host,
            username_hint: username_hint.trim().to_string(),
            require_https,
            created_at: Utc::now().to_rfc3339(),
        };
        map.insert(rec.binding_id.clone(), rec.clone());
        self.save_bindings(&map)?;
        Ok(rec)
    }

    /// List credential bindings (NEVER includes raw secrets).
    pub fn list_bindings(&self) -> Vec<BrowserCredentialBinding> {
        let _g = self.lock.lock();
        self.load_bindings().into_values().collect()
    }

    pub fn remove_binding(&self, binding_id: &str) -> Result<bool, String> {
        let _g = self.lock.lock();
        let mut map = self.load_bindings();
        let existed = map.remove(binding_id.trim()).is_some();
        self.vault
            .set_secret(binding_id.trim(), "")
            .map_err(|e| format!("Failed wiping DPAPI browser credential: {e}"))?;
        self.save_bindings(&map)?;
        Ok(existed)
    }

    /// Decrypt and return the credential ONLY if `current_url` matches the bound origin and operator confirmed.
    pub fn resolve_secret_for_origin(
        &self,
        binding_id: &str,
        current_url: &str,
        approval_confirmed: bool,
    ) -> Result<String, String> {
        if !approval_confirmed {
            return Err("Explicit operator approval is required before injecting stored credentials.".to_string());
        }
        let _g = self.lock.lock();
        let map = self.load_bindings();
        let binding = map
            .get(binding_id.trim())
            .ok_or_else(|| format!("Credential binding '{binding_id}' was not found."))?;

        let parsed = Url::parse(current_url)
            .map_err(|e| format!("Invalid current page URL for credential injection: {e}"))?;
        if binding.require_https && parsed.scheme() != "https" {
            return Err(format!(
                "Security Policy blocked credential injection over non-HTTPS scheme '{}'.",
                parsed.scheme()
            ));
        }
        let page_host = parsed
            .host_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let page_authority = parsed
            .port()
            .map(|p| format!("{page_host}:{p}"))
            .unwrap_or_else(|| page_host.clone());
        let allowed_raw = binding.origin_host.trim().to_ascii_lowercase();
        let origin_ok = if allowed_raw.contains(':') {
            page_authority == allowed_raw
        } else {
            page_host == allowed_raw
        };
        if !origin_ok {
            return Err(format!(
                "Origin mismatch: binding '{binding_id}' is bound strictly to '{allowed_raw}', not '{page_authority}'."
            ));
        }

        self.vault
            .get_secret(&binding.binding_id)
            .map_err(|e| format!("DPAPI credential unlock failed: {e}"))?
            .ok_or_else(|| format!("No encrypted secret present for binding '{binding_id}'."))
    }
}

pub(crate) type BrowserJobHandle = WinJobObject;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn credential_broker_enforces_origin_and_approval_with_dpapi() {
        let dir = tempdir().unwrap();
        let broker = BrowserCredentialBroker::open(dir.path());
        let secret = "super_secret_token_value_999";
        let binding = broker
            .store_binding(
                "gh_login",
                "GitHub Token",
                "github.com",
                "octocat",
                secret,
                true,
            )
            .unwrap();
        assert_eq!(binding.origin_host, "github.com");
        assert!(broker
            .resolve_secret_for_origin("gh_login", "https://github.com/login", false)
            .is_err());
        assert!(broker
            .resolve_secret_for_origin("gh_login", "https://evil-phish.example/login", true)
            .is_err());
        assert!(broker
            .resolve_secret_for_origin("gh_login", "http://github.com/login", true)
            .is_err());
        let ok = broker
            .resolve_secret_for_origin("gh_login", "https://github.com/login", true)
            .unwrap();
        assert_eq!(ok, secret);

        // Listed metadata never leaks plaintext secret
        let raw_list = serde_json::to_string(&broker.list_bindings()).unwrap();
        assert!(!raw_list.contains(secret));
    }

    #[test]
    fn persistent_profile_registry_tracks_isolated_dirs() {
        let dir = tempdir().unwrap();
        let reg = PersistentProfileRegistry::open(dir.path());
        let p = reg
            .register_or_touch("work github", "prof_default", Some("Work GitHub"), &["github.com".into()])
            .unwrap();
        assert!(Path::new(&p.directory).is_dir());
        assert_eq!(reg.list().len(), 1);
    }
}
