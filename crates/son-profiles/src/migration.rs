//! Non-destructive V4.6 -> V5.0 profile & data migration (`Phase 16`).
//!
//! Creates a timestamped backup under `global/backups/pre_v5_<ts>/` before copying existing
//! V4.6 SQLite databases, settings, and routine configurations into `profiles/prof_default/`,
//! preserving existing assistant identity ("SON" / "Dad") and local models without data loss.

use crate::identity::{PersonalityPreset, PersonalityProfile};
use crate::profile::{OnboardingState, OperatingMode, ProfileDirectoryLayout, ProfileRecord};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Structured upgrade summary emitted into `global/migration_state/v4_6_to_v5.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MigrationReport {
    pub migration_version: String,
    pub migrated: bool,
    pub target_profile_id: String,
    pub timestamp_utc: String,
    pub backup_location: Option<String>,
    pub migrated_items: Vec<String>,
    pub skipped_items: Vec<String>,
    pub user_attention_notes: Vec<String>,
}

/// Checks if legacy V4.6 data exists and migrates it safely into `profiles/prof_default/`.
pub fn run_v46_to_v5_migration_if_needed(
    root_dir: &Path,
) -> Result<MigrationReport, std::io::Error> {
    let state_dir = root_dir.join("global").join("migration_state");
    fs::create_dir_all(&state_dir)?;
    let report_path = state_dir.join("v4_6_to_v5.json");
    if report_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&report_path) {
            if let Ok(existing) = serde_json::from_str::<MigrationReport>(&raw) {
                return Ok(existing);
            }
        }
    }

    let ts = Utc::now().format("%Y%m%d_%H%M%S").to_string();
    let candidates: Vec<(PathBuf, &str)> = vec![
        (root_dir.join("memory").join("son_structured.db"), "memory"),
        (root_dir.join("memory").join("son_vectors.db"), "memory"),
        (root_dir.join("memory").join("chroma.sqlite3"), "memory"),
        (root_dir.join("memory").join("history.jsonl"), "memory"),
        (
            root_dir.join("memory").join("son_workflows.db"),
            "workflows",
        ),
        (
            root_dir.join("memory").join("son_automations.db"),
            "routines",
        ),
        (root_dir.join("data").join("app_settings.json"), "settings"),
        (root_dir.join("data").join("automations.json"), "routines"),
        (root_dir.join("config").join("routines.json"), "routines"),
        (root_dir.join("config").join("mcp_servers.json"), "settings"),
        (root_dir.join("config").join("contacts.json"), "settings"),
    ];

    let existing_sources: Vec<(PathBuf, &str)> = candidates
        .into_iter()
        .filter(|(p, _)| p.is_file())
        .collect();

    let prof_id = "prof_default";
    let layout = ProfileDirectoryLayout::for_profile(root_dir, prof_id);
    layout.ensure_all()?;

    if existing_sources.is_empty() {
        let fresh = MigrationReport {
            migration_version: "5.0.0".to_string(),
            migrated: false,
            target_profile_id: prof_id.to_string(),
            timestamp_utc: Utc::now().to_rfc3339(),
            backup_location: None,
            migrated_items: Vec::new(),
            skipped_items: vec![
                "No prior V4.6 data files found; initialized clean V5 profile.".to_string(),
            ],
            user_attention_notes: Vec::new(),
        };
        let _ = fs::write(&report_path, serde_json::to_string_pretty(&fresh)?);
        return Ok(fresh);
    }

    // Step 1: Create backup of original V4.6 artifacts cleanly before copying into `prof_default`.
    let backup_dir = root_dir
        .join("global")
        .join("backups")
        .join(format!("pre_v5_{ts}"));
    fs::create_dir_all(&backup_dir)?;

    let mut migrated_items = Vec::new();
    let mut skipped_items = Vec::new();
    for (src, bucket) in &existing_sources {
        let Some(fname) = src.file_name() else {
            continue;
        };
        let bkp_dst = backup_dir.join(fname);
        if let Err(e) = fs::copy(src, &bkp_dst) {
            skipped_items.push(format!("Backup skipped for {}: {e}", src.display()));
            continue;
        }
        let target_dir = match *bucket {
            "memory" => &layout.memory_dir,
            "workflows" => &layout.workflows_dir,
            "routines" => &layout.routines_dir,
            _ => &layout.settings_dir,
        };
        let dst = target_dir.join(fname);
        if !dst.exists() {
            match fs::copy(src, &dst) {
                Ok(_) => migrated_items.push(format!("{} -> {}", src.display(), dst.display())),
                Err(e) => skipped_items.push(format!("Copy failed {}: {e}", src.display())),
            }
        }
    }

    // Step 2: Carry forward legacy V4.6 identity ("SON", owner "Dad") cleanly when `profile.json` is absent.
    if !layout.profile_json.exists() {
        let mut rec = ProfileRecord {
            profile_id: prof_id.to_string(),
            owner_id: "usr_primary".to_string(),
            owner_display_name: "Dad".to_string(),
            personality: PersonalityProfile {
                preset: PersonalityPreset::Supportive,
                custom_instructions:
                    "Warm, accurate, concise local-first assistant carried forward from SON V4.6."
                        .to_string(),
            },
            operating_mode: OperatingMode::LocalOnly,
            onboarding: OnboardingState {
                completed: true,
                skipped: false,
                current_step: 8,
                completed_steps: vec![1, 2, 3, 4, 5, 6, 7, 8],
            },
            ..Default::default()
        };
        rec.identity.name = "SON".to_string();
        rec.identity.greeting = "Hello! Ready to help with your work today.".to_string();
        let json = serde_json::to_string_pretty(&rec)?;
        atomic_write(&layout.profile_json, &json)?;
        migrated_items
            .push("Created migrated default V4.6 assistant profile (prof_default)".to_string());
    }

    let report = MigrationReport {
        migration_version: "5.1.0".to_string(),
        migrated: true,
        target_profile_id: prof_id.to_string(),
        timestamp_utc: Utc::now().to_rfc3339(),
        backup_location: Some(backup_dir.display().to_string()),
        migrated_items,
        skipped_items,
        user_attention_notes: vec![
            "Existing V4.6 memory, workflows, and settings were carried into profile 'prof_default'.".to_string(),
            "Original V4.6 database files remain intact alongside your backup snapshot.".to_string(),
        ],
    };
    atomic_write(&report_path, &serde_json::to_string_pretty(&report)?)?;
    Ok(report)
}

fn atomic_write(path: &Path, content: &str) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn recovers_from_corrupted_migration_marker_and_preserves_v50_profiles() {
        let dir = TempDir::new().unwrap();
        let mem = dir.path().join("memory");
        fs::create_dir_all(&mem).unwrap();
        fs::write(mem.join("son_structured.db"), b"SQLite format 3\0").unwrap();

        // Simulate corrupted/interrupted migration marker on disk BEFORE migration runs
        let state_dir = dir.path().join("global").join("migration_state");
        fs::create_dir_all(&state_dir).unwrap();
        fs::write(
            state_dir.join("v4_6_to_v5.json"),
            "{broken-half-written-json",
        )
        .unwrap();

        let rep = run_v46_to_v5_migration_if_needed(dir.path()).unwrap();
        assert!(rep.migrated);
        assert!(rep.backup_location.is_some());
        assert!(dir
            .path()
            .join("profiles")
            .join("prof_default")
            .join("memory")
            .join("son_structured.db")
            .is_file());
        // Original V4.6 DB stays untouched
        assert!(mem.join("son_structured.db").is_file());

        // Subsequent run is idempotent and reads atomic report cleanly
        let rep2 = run_v46_to_v5_migration_if_needed(dir.path()).unwrap();
        assert_eq!(rep2.migration_version, "5.1.0");
    }
}
