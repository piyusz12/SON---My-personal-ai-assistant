//! Profile-isolated runtime state bundling (`MemoryManager`, `ProviderRouter`,
//! `ConnectorManager`, `SkillsManager`) and agent-mode gating helpers for `SonOrchestrator` (`SON V5.0`).

use crate::skills::SkillsManager;
use parking_lot::Mutex;
use serde_json::Value;
use son_config::PathsConfig;
use son_connectors::ConnectorManager;
use son_memory::MemoryManager;
use son_profiles::{
    run_v46_to_v5_migration_if_needed, AgentMode, MigrationReport, ProfileManager, ProfileRecord,
};
use son_providers::ProviderRouter;
use son_tools::DefensiveToolRegistry;
use std::collections::HashMap;
use std::sync::Arc;

/// Isolated per-profile runtime subsystems: never leaks memory, secrets, providers, or connectors across profiles.
#[derive(Debug)]
pub struct ProfileRuntimeState {
    pub profile_id: String,
    pub memory: Arc<MemoryManager>,
    pub providers: Arc<ProviderRouter>,
    pub connectors: Arc<ConnectorManager>,
    pub skills: Arc<SkillsManager>,
}

/// Manages `ProfileManager` + cached isolated `ProfileRuntimeState` instances inside `SonOrchestrator`.
#[derive(Debug)]
pub struct V5PlatformController {
    pub profiles: Arc<ProfileManager>,
    pub migration: MigrationReport,
    workspace_skills_dir: std::path::PathBuf,
    states: Mutex<HashMap<String, Arc<ProfileRuntimeState>>>,
}

impl V5PlatformController {
    /// Initializes V5 `ProfileManager` under `paths.root_dir/profiles`, runs one-time
    /// non-destructive V4.6 -> V5 migration if legacy data exists, and prepares the active profile.
    pub fn open(paths: &PathsConfig) -> Result<Self, String> {
        let migration = run_v46_to_v5_migration_if_needed(&paths.root_dir).unwrap_or_else(|_| {
            MigrationReport {
                migration_version: "5.0.0".to_string(),
                migrated: false,
                target_profile_id: "prof_default".to_string(),
                timestamp_utc: String::new(),
                backup_location: None,
                migrated_items: Vec::new(),
                skipped_items: Vec::new(),
                user_attention_notes: Vec::new(),
            }
        });
        let profiles = Arc::new(
            ProfileManager::open(&paths.root_dir)
                .map_err(|e| format!("Failed opening ProfileManager: {e}"))?,
        );

        Ok(Self {
            profiles,
            migration,
            workspace_skills_dir: paths.skills_dir.clone(),
            states: Mutex::new(HashMap::new()),
        })
    }

    pub fn active_profile(&self) -> ProfileRecord {
        self.profiles.active_profile()
    }

    pub fn state_for_active(
        &self,
        registry: &DefensiveToolRegistry,
    ) -> Result<Arc<ProfileRuntimeState>, String> {
        let pid = self.profiles.active_profile_id();
        self.state_for_profile(&pid, registry)
    }

    pub fn state_for_profile(
        &self,
        profile_id: &str,
        registry: &DefensiveToolRegistry,
    ) -> Result<Arc<ProfileRuntimeState>, String> {
        if let Some(existing) = self.states.lock().get(profile_id).cloned() {
            return Ok(existing);
        }

        let layout = self
            .profiles
            .layout_for(profile_id)
            .map_err(|e| e.to_string())?;
        layout.ensure_all().map_err(|e| e.to_string())?;
        let vault = Arc::new(
            self.profiles
                .vault_for(profile_id)
                .map_err(|e| e.to_string())?,
        );
        let memory = Arc::new(MemoryManager::open(&layout.memory_dir).map_err(|e| {
            format!("Failed opening isolated MemoryManager for '{profile_id}': {e}")
        })?);
        let providers = Arc::new(ProviderRouter::open(&layout.root, Arc::clone(&vault)));
        let connectors = Arc::new(ConnectorManager::open(&layout.root, Arc::clone(&vault)));
        connectors.register_tools(registry);
        let skills = Arc::new(SkillsManager::open(
            &layout.root,
            &self.workspace_skills_dir,
        ));

        let state = Arc::new(ProfileRuntimeState {
            profile_id: profile_id.to_string(),
            memory,
            providers,
            connectors,
            skills,
        });
        self.states
            .lock()
            .insert(profile_id.to_string(), Arc::clone(&state));
        Ok(state)
    }

    /// Switches active profile and rebinds active profile's connectors into `DefensiveToolRegistry`.
    pub fn switch_active_profile(
        &self,
        profile_id: &str,
        registry: &DefensiveToolRegistry,
    ) -> Result<Arc<ProfileRuntimeState>, String> {
        self.profiles
            .switch_profile(profile_id)
            .map_err(|e| e.to_string())?;
        let state = self.state_for_profile(profile_id, registry)?;
        state.connectors.register_tools(registry);
        Ok(state)
    }

    /// Evicts cached runtime handles before deleting a profile directory so SQLite locks release cleanly.
    pub fn release_profile_handles(&self, profile_id: &str) {
        self.states.lock().remove(profile_id);
    }
}

/// Filters/prioritizes tool schemas offered to the LLM according to the active `AgentMode`.
/// Security policy & approvals still enforce every call at execution time.
pub fn filter_tools_for_agent_mode(tools: Vec<Value>, mode: AgentMode) -> Vec<Value> {
    match mode {
        AgentMode::Ask => Vec::new(),
        AgentMode::Research => tools
            .into_iter()
            .filter(|t| {
                let name = tool_fn_name(t).to_ascii_lowercase();
                let is_browser_read = matches!(
                    name.as_str(),
                    "browser.launch"
                        | "browser.open_tab"
                        | "browser.navigate"
                        | "browser.inspect_page"
                        | "browser.extract_text"
                        | "browser.read_text"
                        | "browser.screenshot"
                        | "browser.list_tabs"
                        | "browser_open"
                        | "browser_navigate"
                        | "browser_read"
                );
                let is_ro_conn = name.starts_with("conn.")
                    && !name.contains("create_")
                    && !name.contains("send_")
                    && !name.contains("post_")
                    && !name.contains("upload_")
                    && !name.contains("delete_")
                    && !name.contains("update_");
                name.starts_with("web_")
                    || name == "fetch_webpage"
                    || is_browser_read
                    || name.starts_with("read_")
                    || name.starts_with("get_")
                    || name.starts_with("list_")
                    || name.starts_with("search_")
                    || matches!(
                        name.as_str(),
                        "recall_facts" | "semantic_search" | "system_info" | "check_weather"
                    )
                    || is_ro_conn
            })
            .collect(),
        AgentMode::Automation => tools
            .into_iter()
            .filter(|t| {
                let name = tool_fn_name(t);
                name.contains("routine")
                    || name.contains("workflow")
                    || name.starts_with("conn.")
                    || name == "system_info"
            })
            .collect(),
        AgentMode::ComputerUse => tools
            .into_iter()
            .filter(|t| {
                let name = tool_fn_name(t);
                name.starts_with("browser.")
                    || name.starts_with("browser_")
                    || name.starts_with("computer.")
                    || name.contains("window")
                    || name.contains("screen")
                    || name.contains("click")
                    || name.contains("scroll")
                    || name.contains("type")
                    || name.contains("hotkey")
                    || name.contains("app")
                    || name.contains("volume")
                    || name.contains("mute")
                    || name.contains("media")
                    || name.contains("brightness")
                    || name == "lock_pc"
            })
            .collect(),
        AgentMode::Developer => tools
            .into_iter()
            .filter(|t| {
                let name = tool_fn_name(t);
                name.starts_with("git_")
                    || name.starts_with("docker_")
                    || name.starts_with("vscode_")
                    || name.contains("file")
                    || name.contains("terminal")
                    || name.contains("python")
                    || name.starts_with("py.")
                    || name.starts_with("conn.github.")
            })
            .collect(),
        AgentMode::Task => tools,
    }
}

fn tool_fn_name(schema: &Value) -> &str {
    schema
        .pointer("/function/name")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
}
