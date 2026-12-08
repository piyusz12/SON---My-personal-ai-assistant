//! Isolated multi-profile store, CRUD lifecycle, authorization checks, export/import, and deletion.

use crate::identity::{AssistantIdentity, PersonalityPreset, PersonalityProfile};
use crate::migration::{run_v46_to_v5_migration_if_needed, MigrationReport};
use crate::profile::{
    is_safe_profile_id, AgentMode, OperatingMode, PrivacySettings, ProfileDirectoryLayout,
    ProfileRecord,
};
use chrono::Utc;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use son_windows::{DpapiError, DpapiSecretVault};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

/// Errors returned by `ProfileManager` during creation, switching, export, or deletion.
#[derive(Debug, Error)]
pub enum ProfileError {
    #[error("Profile '{0}' not found.")]
    NotFound(String),

    #[error(
        "Security Error: cross-profile access denied from '{actor_profile}' to '{target_profile}'."
    )]
    CrossProfileDenied {
        actor_profile: String,
        target_profile: String,
    },

    #[error("Profile validation failed: {0}")]
    InvalidInput(String),

    #[error("Explicit confirmation required before exporting or deleting profile '{0}'.")]
    ConfirmationRequired(String),

    #[error("Cannot delete the sole remaining assistant profile '{0}'.")]
    LastProfileProtected(String),

    #[error("DPAPI credential vault error: {0}")]
    Vault(#[from] DpapiError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ProfilesIndex {
    active_profile_id: String,
    profile_ids: Vec<String>,
}

/// Lightweight profile summary returned over IPC lists and desktop headers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSummary {
    pub profile_id: String,
    pub owner_id: String,
    pub owner_display_name: String,
    pub assistant_name: String,
    pub aliases: Vec<String>,
    pub avatar: String,
    pub preset: PersonalityPreset,
    pub operating_mode: OperatingMode,
    pub onboarding_completed: bool,
    pub is_active: bool,
}

/// Non-secret portable export format (`Phase 13` Data Portability). Zero credentials included!
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileExportBundle {
    pub schema_version: String,
    pub exported_at_utc: String,
    pub credentials_included: bool,
    pub profile: ProfileRecord,
    #[serde(default)]
    pub approved_facts: Vec<Value>,
    #[serde(default)]
    pub non_secret_providers: Value,
    #[serde(default)]
    pub workflow_templates: Vec<Value>,
}

/// Central thread-safe manager for independent local personal assistant profiles.
#[derive(Debug)]
pub struct ProfileManager {
    root_dir: PathBuf,
    index_path: PathBuf,
    active_id: RwLock<String>,
    profiles: RwLock<BTreeMap<String, ProfileRecord>>,
    migration_report: MigrationReport,
}

impl ProfileManager {
    /// Opens the multi-profile registry under `root_dir`, runs one-time V4.6 migration if needed,
    /// and ensures an active default profile exists cleanly.
    pub fn open(root_dir: impl Into<PathBuf>) -> Result<Self, ProfileError> {
        let root_dir = root_dir.into();
        let global_dir = root_dir.join("global");
        fs::create_dir_all(global_dir.join("app_config"))?;
        fs::create_dir_all(global_dir.join("runtime"))?;
        fs::create_dir_all(global_dir.join("diagnostics"))?;
        fs::create_dir_all(root_dir.join("profiles"))?;

        let migration_report = run_v46_to_v5_migration_if_needed(&root_dir)?;

        let index_path = global_dir.join("app_config").join("profiles_index.json");
        let mut profiles = BTreeMap::new();

        // Load every existing `profiles/*/profile.json` directory safely.
        if let Ok(entries) = fs::read_dir(root_dir.join("profiles")) {
            for ent in entries.flatten() {
                let path = ent.path();
                if !path.is_dir() {
                    continue;
                }
                let p_json = path.join("profile.json");
                let p_bak = path.join("profile.json.bak");
                let loaded = if p_json.is_file() {
                    fs::read_to_string(&p_json)
                        .ok()
                        .and_then(|raw| serde_json::from_str::<ProfileRecord>(&raw).ok())
                } else {
                    None
                }
                .or_else(|| {
                    if p_bak.is_file() {
                        fs::read_to_string(&p_bak)
                            .ok()
                            .and_then(|raw| serde_json::from_str::<ProfileRecord>(&raw).ok())
                    } else {
                        None
                    }
                });
                if let Some(rec) = loaded {
                    profiles.insert(rec.profile_id.clone(), rec);
                }
            }
        }

        // Seed fresh first-run profile if zero profiles exist on disk.
        if profiles.is_empty() {
            let def = ProfileRecord::default();
            let layout = ProfileDirectoryLayout::for_profile(&root_dir, &def.profile_id);
            layout.ensure_all()?;
            fs::write(
                &layout.profile_json,
                serde_json::to_string_pretty(&def).unwrap_or_default(),
            )?;
            profiles.insert(def.profile_id.clone(), def);
        }

        let mut active_id = if index_path.is_file() {
            fs::read_to_string(&index_path)
                .ok()
                .and_then(|s| serde_json::from_str::<ProfilesIndex>(&s).ok())
                .map(|idx| idx.active_profile_id)
                .unwrap_or_default()
        } else {
            String::new()
        };
        if !profiles.contains_key(&active_id) {
            active_id = profiles
                .keys()
                .next()
                .cloned()
                .unwrap_or_else(|| "prof_default".to_string());
        }

        let mgr = Self {
            root_dir,
            index_path,
            active_id: RwLock::new(active_id),
            profiles: RwLock::new(profiles),
            migration_report,
        };
        mgr.save_index()?;
        Ok(mgr)
    }

    pub fn migration_report(&self) -> &MigrationReport {
        &self.migration_report
    }

    pub fn active_profile_id(&self) -> String {
        self.active_id.read().clone()
    }

    pub fn active_profile(&self) -> ProfileRecord {
        let id = self.active_profile_id();
        self.profiles.read().get(&id).cloned().unwrap_or_default()
    }

    pub fn get_profile(&self, profile_id: &str) -> Result<ProfileRecord, ProfileError> {
        if !is_safe_profile_id(profile_id) {
            return Err(ProfileError::InvalidInput(format!(
                "Invalid profile identifier '{profile_id}'."
            )));
        }
        self.profiles
            .read()
            .get(profile_id)
            .cloned()
            .ok_or_else(|| ProfileError::NotFound(profile_id.to_string()))
    }

    pub fn layout_for(&self, profile_id: &str) -> Result<ProfileDirectoryLayout, ProfileError> {
        if !is_safe_profile_id(profile_id) {
            return Err(ProfileError::InvalidInput(format!(
                "Invalid profile identifier '{profile_id}'."
            )));
        }
        if !self.profiles.read().contains_key(profile_id) {
            return Err(ProfileError::NotFound(profile_id.to_string()));
        }
        Ok(ProfileDirectoryLayout::for_profile(
            &self.root_dir,
            profile_id,
        ))
    }

    pub fn active_layout(&self) -> ProfileDirectoryLayout {
        let id = self.active_profile_id();
        ProfileDirectoryLayout::for_profile(&self.root_dir, &id)
    }

    pub fn vault_for(&self, profile_id: &str) -> Result<DpapiSecretVault, ProfileError> {
        let layout = self.layout_for(profile_id)?;
        Ok(DpapiSecretVault::open(layout.credentials_vault, profile_id))
    }

    /// Enforces strict per-profile isolation unless explicit sharing is authorized.
    pub fn authorize_profile_access(
        &self,
        actor_profile_id: &str,
        target_profile_id: &str,
    ) -> Result<(), ProfileError> {
        if actor_profile_id != target_profile_id {
            return Err(ProfileError::CrossProfileDenied {
                actor_profile: actor_profile_id.to_string(),
                target_profile: target_profile_id.to_string(),
            });
        }
        Ok(())
    }

    pub fn list_summaries(&self) -> Vec<ProfileSummary> {
        let active = self.active_profile_id();
        self.profiles
            .read()
            .values()
            .map(|p| ProfileSummary {
                profile_id: p.profile_id.clone(),
                owner_id: p.owner_id.clone(),
                owner_display_name: p.owner_display_name.clone(),
                assistant_name: p.identity.name.clone(),
                aliases: p.identity.aliases.clone(),
                avatar: p.identity.avatar.clone(),
                preset: p.personality.preset,
                operating_mode: p.operating_mode,
                onboarding_completed: p.onboarding.completed,
                is_active: p.profile_id == active,
            })
            .collect()
    }

    /// Creates a new isolated personal assistant profile with an immutable `profile_id`.
    pub fn create_profile(
        &self,
        assistant_name: &str,
        owner_display_name: &str,
        preset: PersonalityPreset,
        operating_mode: OperatingMode,
    ) -> Result<ProfileRecord, ProfileError> {
        let clean_name = assistant_name.trim();
        if clean_name.is_empty() {
            return Err(ProfileError::InvalidInput(
                "assistant_name cannot be empty".to_string(),
            ));
        }
        let pid = format!("prof_{}", &Uuid::new_v4().simple().to_string()[..12]);
        let oid = format!("usr_{}", &Uuid::new_v4().simple().to_string()[..10]);
        let now = Utc::now().to_rfc3339();
        let rec = ProfileRecord {
            profile_id: pid.clone(),
            owner_id: oid,
            owner_display_name: if owner_display_name.trim().is_empty() {
                "Owner".to_string()
            } else {
                owner_display_name.trim().to_string()
            },
            identity: AssistantIdentity {
                name: clean_name.to_string(),
                aliases: Vec::new(),
                greeting: format!("Hello, I'm {clean_name}. What would you like to work on?"),
                ..Default::default()
            },
            personality: PersonalityProfile {
                preset,
                custom_instructions: String::new(),
            },
            operating_mode,
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        };

        let layout = ProfileDirectoryLayout::for_profile(&self.root_dir, &pid);
        layout.ensure_all()?;
        self.persist_profile(&rec)?;
        self.profiles.write().insert(pid, rec.clone());
        self.save_index()?;
        Ok(rec)
    }

    /// Switches the active profile cleanly and persists index state.
    pub fn switch_profile(&self, profile_id: &str) -> Result<ProfileRecord, ProfileError> {
        let rec = self.get_profile(profile_id)?;
        *self.active_id.write() = profile_id.to_string();
        self.save_index()?;
        Ok(rec)
    }

    /// Renames an assistant cleanly while preserving immutable `profile_id`, `owner_id`, and memory.
    pub fn rename_assistant(
        &self,
        profile_id: &str,
        new_name: &str,
        new_aliases: Option<Vec<String>>,
    ) -> Result<ProfileRecord, ProfileError> {
        let clean = new_name.trim();
        if clean.is_empty() {
            return Err(ProfileError::InvalidInput(
                "Assistant name cannot be empty".to_string(),
            ));
        }
        let mut rec = self.get_profile(profile_id)?;
        rec.identity.name = clean.to_string();
        if let Some(aliases) = new_aliases {
            rec.identity.aliases = aliases
                .into_iter()
                .map(|a| a.trim().to_string())
                .filter(|a| !a.is_empty())
                .collect();
        }
        rec.updated_at = Utc::now().to_rfc3339();
        self.persist_profile(&rec)?;
        self.profiles
            .write()
            .insert(rec.profile_id.clone(), rec.clone());
        Ok(rec)
    }

    /// Persists arbitrary validated edits to `profile_id`, enforcing immutable `profile_id`/`owner_id`.
    pub fn update_profile(
        &self,
        mut updated: ProfileRecord,
    ) -> Result<ProfileRecord, ProfileError> {
        let existing = self.get_profile(&updated.profile_id)?;
        // Never allow callers to alter immutable identity keys via profile update!
        updated.profile_id = existing.profile_id;
        updated.owner_id = existing.owner_id;
        updated.created_at = existing.created_at;
        updated.updated_at = Utc::now().to_rfc3339();
        if updated.identity.name.trim().is_empty() {
            updated.identity.name = existing.identity.name;
        }
        self.persist_profile(&updated)?;
        self.profiles
            .write()
            .insert(updated.profile_id.clone(), updated.clone());
        Ok(updated)
    }

    /// Sets operating mode (`LocalOnly` / `CloudPowered` / `Hybrid`) and/or default agent mode cleanly.
    pub fn set_modes(
        &self,
        profile_id: &str,
        operating_mode: Option<OperatingMode>,
        default_agent_mode: Option<AgentMode>,
        privacy: Option<PrivacySettings>,
    ) -> Result<ProfileRecord, ProfileError> {
        let mut rec = self.get_profile(profile_id)?;
        if let Some(op) = operating_mode {
            rec.operating_mode = op;
        }
        if let Some(am) = default_agent_mode {
            rec.default_agent_mode = am;
        }
        if let Some(priv_cfg) = privacy {
            rec.privacy = priv_cfg;
        }
        self.update_profile(rec)
    }

    /// Exports non-secret profile settings, identity, approved facts, and workflow templates (`confirmed: true`).
    pub fn export_profile(
        &self,
        profile_id: &str,
        dest_path: &Path,
        approved_facts: Vec<Value>,
        workflow_templates: Vec<Value>,
        confirmed: bool,
    ) -> Result<ProfileExportBundle, ProfileError> {
        if !confirmed {
            return Err(ProfileError::ConfirmationRequired(profile_id.to_string()));
        }
        if dest_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(ProfileError::InvalidInput(
                "Export destination cannot contain parent directory traversal ('..').".to_string(),
            ));
        }
        let rec = self.get_profile(profile_id)?;
        let layout = self.layout_for(profile_id)?;
        let providers_path = if layout
            .root
            .join("providers")
            .join("providers.json")
            .is_file()
        {
            layout.root.join("providers").join("providers.json")
        } else {
            layout.providers_json.clone()
        };
        let providers_val = if providers_path.is_file() {
            fs::read_to_string(&providers_path)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };

        let bundle = ProfileExportBundle {
            schema_version: "5.0".to_string(),
            exported_at_utc: Utc::now().to_rfc3339(),
            credentials_included: false,
            profile: rec,
            approved_facts,
            non_secret_providers: providers_val,
            workflow_templates,
        };
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(
            dest_path,
            serde_json::to_string_pretty(&bundle).unwrap_or_default(),
        )?;
        Ok(bundle)
    }

    /// Imports a non-secret `ProfileExportBundle` as a brand-new isolated profile.
    pub fn import_profile(&self, src_path: &Path) -> Result<ProfileRecord, ProfileError> {
        let raw = fs::read_to_string(src_path)?;
        let bundle: ProfileExportBundle = serde_json::from_str(&raw)
            .map_err(|e| ProfileError::InvalidInput(format!("Invalid profile bundle: {e}")))?;

        let mut rec = bundle.profile;
        let new_pid = format!("prof_{}", &Uuid::new_v4().simple().to_string()[..12]);
        let new_oid = format!("usr_{}", &Uuid::new_v4().simple().to_string()[..10]);
        rec.profile_id = new_pid.clone();
        rec.owner_id = new_oid;
        rec.updated_at = Utc::now().to_rfc3339();

        let layout = ProfileDirectoryLayout::for_profile(&self.root_dir, &new_pid);
        layout.ensure_all()?;
        if !bundle.non_secret_providers.is_null() {
            let _ = fs::write(
                &layout.providers_json,
                serde_json::to_string_pretty(&bundle.non_secret_providers).unwrap_or_default(),
            );
        }
        self.persist_profile(&rec)?;
        self.profiles.write().insert(new_pid, rec.clone());
        self.save_index()?;
        Ok(rec)
    }

    /// Deletes a profile directory and purges its DPAPI credential vault cleanly.
    pub fn delete_profile(&self, profile_id: &str, confirmed: bool) -> Result<(), ProfileError> {
        if !confirmed {
            return Err(ProfileError::ConfirmationRequired(profile_id.to_string()));
        }
        if self.profiles.read().len() <= 1 {
            return Err(ProfileError::LastProfileProtected(profile_id.to_string()));
        }
        let layout = self.layout_for(profile_id)?;
        let vault = DpapiSecretVault::open(&layout.credentials_vault, profile_id);
        let _ = vault.purge();
        if layout.root.is_dir() {
            let mut last_err = None;
            for delay_ms in [0u64, 15, 40, 80] {
                if delay_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
                match fs::remove_dir_all(&layout.root) {
                    Ok(()) => {
                        last_err = None;
                        break;
                    }
                    Err(e) => last_err = Some(e),
                }
            }
            if let Some(err) = last_err {
                return Err(err.into());
            }
        }

        let mut map = self.profiles.write();
        map.remove(profile_id);
        let next_active = map.keys().next().cloned().unwrap_or_default();
        drop(map);

        if self.active_profile_id() == profile_id && !next_active.is_empty() {
            *self.active_id.write() = next_active;
        }
        self.save_index()?;
        Ok(())
    }

    /// Builds a quick map from `profile_id -> assistant_name` for diagnostics/UI.
    pub fn profile_names_map(&self) -> HashMap<String, String> {
        self.profiles
            .read()
            .iter()
            .map(|(k, v)| (k.clone(), v.identity.name.clone()))
            .collect()
    }

    fn persist_profile(&self, rec: &ProfileRecord) -> Result<(), ProfileError> {
        let layout = ProfileDirectoryLayout::for_profile(&self.root_dir, &rec.profile_id);
        layout.ensure_all()?;
        if layout.profile_json.is_file() {
            let bak = layout.root.join("profile.json.bak");
            let _ = fs::copy(&layout.profile_json, bak);
        }
        let tmp = layout.profile_json.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(rec).unwrap_or_default())?;
        fs::rename(&tmp, &layout.profile_json)?;
        Ok(())
    }

    fn save_index(&self) -> Result<(), ProfileError> {
        let idx = ProfilesIndex {
            active_profile_id: self.active_id.read().clone(),
            profile_ids: self.profiles.read().keys().cloned().collect(),
        };
        let tmp = self.index_path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(&idx).unwrap_or_default())?;
        fs::rename(&tmp, &self.index_path)?;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::PromptBuilder;
    use serde_json::json;
    use tempfile::TempDir;

    #[test]
    fn multi_profile_creation_rename_isolation_migration_and_deletion() {
        let dir = TempDir::new().expect("tempdir");

        // Seed legacy V4.6 DB before opening ProfileManager -> verify Phase 16 migration!
        fs::create_dir_all(dir.path().join("memory")).unwrap();
        fs::write(
            dir.path().join("memory").join("son_structured.db"),
            b"SQLite format 3\0",
        )
        .unwrap();

        let mgr = ProfileManager::open(dir.path()).expect("open ProfileManager");
        assert!(mgr.migration_report().migrated);
        let def = mgr.active_profile();
        assert_eq!(def.profile_id, "prof_default");
        assert_eq!(def.identity.name, "SON");
        assert!(mgr
            .layout_for("prof_default")
            .unwrap()
            .memory_dir
            .join("son_structured.db")
            .is_file());

        // Create second profile ("Friday") & rename it to ("Nova") -> immutable profile_id preserved!
        let friday = mgr
            .create_profile(
                "Friday",
                "User A",
                PersonalityPreset::Friendly,
                OperatingMode::Hybrid,
            )
            .expect("create Friday");
        let immutable_id = friday.profile_id.clone();
        let renamed = mgr
            .rename_assistant(&immutable_id, "Nova", Some(vec!["Novi".to_string()]))
            .expect("rename");
        assert_eq!(renamed.profile_id, immutable_id);
        assert_eq!(renamed.identity.name, "Nova");

        // Identity query test
        assert!(
            PromptBuilder::answer_identity_query(&renamed.identity, "What should I call you?")
                .unwrap()
                .contains("You can call me Nova.")
        );

        // Cross-profile access block
        assert!(matches!(
            mgr.authorize_profile_access("prof_default", &immutable_id),
            Err(ProfileError::CrossProfileDenied { .. })
        ));

        // Store DPAPI secret for Nova & export without secrets!
        let vault = mgr.vault_for(&immutable_id).unwrap();
        vault
            .set_secret("provider:openai", "sk-never-export-this")
            .unwrap();

        let export_path = dir.path().join("export_nova.json");
        let bundle = mgr
            .export_profile(
                &immutable_id,
                &export_path,
                vec![json!({"fact": "Likes Rust"})],
                vec![],
                true,
            )
            .expect("export");
        assert!(!bundle.credentials_included);
        let raw_export = fs::read_to_string(&export_path).unwrap();
        assert!(!raw_export.contains("sk-never-export-this"));

        // Delete Nova cleanly and verify DPAPI credentials are gone too!
        let vault_path = mgr.layout_for(&immutable_id).unwrap().credentials_vault;
        assert!(vault_path.is_file());
        mgr.delete_profile(&immutable_id, true).expect("delete");
        assert!(!vault_path.exists());
        assert!(mgr.get_profile(&immutable_id).is_err());
    }
}
