//! Multi-profile personal assistant identity, personality, communication style, and V4.6 migration (`son-profiles`).
//!
//! # Role in SON V5.0
//! - Replaces single-user hardcoded identity/persona strings with profile-scoped identities.
//! - Uses immutable `profile_id` and `owner_id` identifiers so renaming an assistant (`"Friday"`,
//!   `"Nova"`, `"Jarvis"`) never changes database folders, workflow IDs, or security identities.
//! - Provides layered prompt construction (`PromptBuilder`) ensuring user personality rules can
//!   customize tone/style without ever overriding platform security or approval gates.

pub mod identity;
pub mod migration;
pub mod profile;
pub mod store;

pub use identity::{
    AssistantIdentity, CommunicationStyle, FormalityLevel, PersonalityPreset, PersonalityProfile,
    PromptBuilder, ResponseLength, VoicePreferences,
};
pub use migration::{run_v46_to_v5_migration_if_needed, MigrationReport};
pub use profile::{
    is_safe_profile_id, AgentMode, OnboardingState, OperatingMode, PrivacySettings,
    ProfileDirectoryLayout, ProfileRecord, CURRENT_PROFILE_SCHEMA_VERSION,
};
pub use store::{ProfileError, ProfileExportBundle, ProfileManager, ProfileSummary};
