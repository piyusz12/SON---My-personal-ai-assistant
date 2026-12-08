//! Profile data model, operating/agent modes, privacy preferences, and directory layout.

use crate::identity::{
    AssistantIdentity, CommunicationStyle, PersonalityProfile, VoicePreferences,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Schema version persisted in each `profile.json`.
pub const CURRENT_PROFILE_SCHEMA_VERSION: &str = "5.0";

/// Global intelligence mode controlling local vs. cloud inference routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OperatingMode {
    #[default]
    LocalOnly,
    CloudPowered,
    Hybrid,
}

impl OperatingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalOnly => "local_only",
            Self::CloudPowered => "cloud_powered",
            Self::Hybrid => "hybrid",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::LocalOnly => "Local",
            Self::CloudPowered => "Cloud",
            Self::Hybrid => "Hybrid",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "local_only" | "local" => Some(Self::LocalOnly),
            "cloud_powered" | "cloud" => Some(Self::CloudPowered),
            "hybrid" => Some(Self::Hybrid),
            _ => None,
        }
    }
}

/// User-facing task-delegation agent mode (selects capability scopes, never bypasses security).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    #[default]
    Ask,
    Research,
    Task,
    ComputerUse,
    Automation,
    Developer,
}

impl AgentMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Research => "research",
            Self::Task => "task",
            Self::ComputerUse => "computer_use",
            Self::Automation => "automation",
            Self::Developer => "developer",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw
            .trim()
            .to_ascii_lowercase()
            .replace(['-', ' '], "_")
            .as_str()
        {
            "ask" => Some(Self::Ask),
            "research" => Some(Self::Research),
            "task" => Some(Self::Task),
            "computer_use" => Some(Self::ComputerUse),
            "automation" => Some(Self::Automation),
            "developer" => Some(Self::Developer),
            _ => None,
        }
    }
}

/// Per-profile privacy boundaries governing personal memory and external cloud transmission.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PrivacySettings {
    pub memory_enabled: bool,
    pub allow_cloud_conversations: bool,
    pub allow_cloud_files: bool,
    pub allow_cloud_images: bool,
    pub allow_cloud_memory: bool,
    pub redact_sensitive_context: bool,
    pub confirm_before_cloud: bool,
    pub share_usage_telemetry: bool,
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self {
            memory_enabled: true,
            allow_cloud_conversations: false,
            allow_cloud_files: false,
            allow_cloud_images: false,
            allow_cloud_memory: false,
            redact_sensitive_context: true,
            confirm_before_cloud: true,
            share_usage_telemetry: false,
        }
    }
}

/// Resumable progress for the Phase 10 First-Run Onboarding Wizard (Steps 1-8).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct OnboardingState {
    pub completed: bool,
    pub skipped: bool,
    pub current_step: u8,
    pub completed_steps: Vec<u8>,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            completed: false,
            skipped: false,
            current_step: 1,
            completed_steps: Vec::new(),
        }
    }
}

/// Complete persisted record for one independent Personal Assistant Profile (`profiles/{profile_id}/profile.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProfileRecord {
    pub schema_version: String,
    /// Immutable internal profile identifier (`prof_*`); NEVER derived from assistant display name.
    pub profile_id: String,
    /// Immutable security principal / owner identifier (`usr_*`).
    pub owner_id: String,
    pub owner_display_name: String,
    pub identity: AssistantIdentity,
    pub personality: PersonalityProfile,
    pub communication: CommunicationStyle,
    pub voice: VoicePreferences,
    pub operating_mode: OperatingMode,
    pub default_agent_mode: AgentMode,
    pub privacy: PrivacySettings,
    pub onboarding: OnboardingState,
    pub favorite_apps: Vec<String>,
    pub work_context: String,
    pub project_context: String,
    pub favorite_services: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Default for ProfileRecord {
    fn default() -> Self {
        let now = chrono::Utc::now().to_rfc3339();
        Self {
            schema_version: CURRENT_PROFILE_SCHEMA_VERSION.to_string(),
            profile_id: "prof_default".to_string(),
            owner_id: "usr_primary".to_string(),
            owner_display_name: "Owner".to_string(),
            identity: AssistantIdentity::default(),
            personality: PersonalityProfile::default(),
            communication: CommunicationStyle::default(),
            voice: VoicePreferences::default(),
            operating_mode: OperatingMode::LocalOnly,
            default_agent_mode: AgentMode::Ask,
            privacy: PrivacySettings::default(),
            onboarding: OnboardingState::default(),
            favorite_apps: Vec::new(),
            work_context: String::new(),
            project_context: String::new(),
            favorite_services: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
        }
    }
}

/// Physical isolated directory tree on disk for a single `profile_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDirectoryLayout {
    pub root: PathBuf,
    pub identity_dir: PathBuf,
    pub settings_dir: PathBuf,
    pub conversations_dir: PathBuf,
    pub memory_dir: PathBuf,
    pub workflows_dir: PathBuf,
    pub routines_dir: PathBuf,
    pub connectors_dir: PathBuf,
    pub exports_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub profile_json: PathBuf,
    pub credentials_vault: PathBuf,
    pub providers_json: PathBuf,
}

/// Validates that a profile identifier contains no path traversal or filesystem control chars.
pub fn is_safe_profile_id(profile_id: &str) -> bool {
    !profile_id.is_empty()
        && profile_id.len() <= 64
        && profile_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

impl ProfileDirectoryLayout {
    /// Derives isolated storage subdirectories strictly under `<root_dir>/profiles/{profile_id}`.
    pub fn for_profile(root_dir: &Path, profile_id: &str) -> Self {
        let base = root_dir.join("profiles").join(profile_id);
        Self {
            identity_dir: base.join("identity"),
            settings_dir: base.join("settings"),
            conversations_dir: base.join("conversations"),
            memory_dir: base.join("memory"),
            workflows_dir: base.join("workflows"),
            routines_dir: base.join("routines"),
            connectors_dir: base.join("connectors"),
            exports_dir: base.join("exports"),
            logs_dir: base.join("logs"),
            profile_json: base.join("profile.json"),
            credentials_vault: base.join("credentials.dpapi"),
            providers_json: base.join("settings").join("providers.json"),
            root: base,
        }
    }

    /// Creates all profile-isolated subdirectories idempotently.
    pub fn ensure_all(&self) -> Result<(), std::io::Error> {
        for dir in [
            &self.root,
            &self.identity_dir,
            &self.settings_dir,
            &self.conversations_dir,
            &self.memory_dir,
            &self.workflows_dir,
            &self.routines_dir,
            &self.connectors_dir,
            &self.exports_dir,
            &self.logs_dir,
        ] {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}
