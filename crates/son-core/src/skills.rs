//! Profile-scoped declarative & Python-worker Skill discovery, validation, and toggle lifecycle (`Phase 7`).
//!
//! Skills customize workflows, prompt guidance, or sandboxed Python worker actions while
//! strictly obeying `SecurityPolicyEngine` risk tiers and approval gates.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillKind {
    DeclarativePrompt,
    PythonWorker,
    ToolBundle,
}

/// Canonical least-privilege skill permission scopes checked at execution time.
pub const KNOWN_SKILL_PERMISSIONS: &[&str] = &[
    "read_only",
    "read_workspace",
    "write_workspace",
    "web_search",
    "browser_read",
    "connector_read",
    "connector_write",
    "python_document",
    "desktop_notification",
];

/// Controlled proposal input prior to static validation & sandbox test gating.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillProposal {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub triggers: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub worker_script: Option<String>,
}

/// Static security & syntax analysis result before a skill can be staged or approved.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillStaticAnalysisReport {
    pub skill_id: String,
    pub safe_to_proceed: bool,
    pub blockers: Vec<String>,
    pub warnings: Vec<String>,
    pub requested_permissions: Vec<String>,
    pub unknown_permissions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct V5SkillRecord {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    pub kind: SkillKind,
    pub source_scope: String,
    pub path: String,
    pub enabled: bool,
    pub triggers: Vec<String>,
    pub permissions: Vec<String>,
    pub instructions: String,
    pub worker_id: Option<String>,
}

impl Default for V5SkillRecord {
    fn default() -> Self {
        Self {
            skill_id: String::new(),
            name: String::new(),
            description: String::new(),
            kind: SkillKind::DeclarativePrompt,
            source_scope: "profile".to_string(),
            path: String::new(),
            enabled: true,
            triggers: Vec::new(),
            permissions: Vec::new(),
            instructions: String::new(),
            worker_id: None,
        }
    }
}

/// Manages skill discovery, validation, enable/disable persistence, and trigger matching per user profile.
#[derive(Debug)]
pub struct SkillsManager {
    profile_skills_dir: PathBuf,
    workspace_skills_dir: PathBuf,
    state_path: PathBuf,
    disabled_ids: Mutex<BTreeSet<String>>,
}

impl SkillsManager {
    pub fn open(profile_root: &Path, workspace_skills_dir: &Path) -> Self {
        let profile_skills_dir = profile_root.join("skills");
        let _ = fs::create_dir_all(&profile_skills_dir);
        let state_path = profile_skills_dir.join("disabled_skills.json");
        let disabled: BTreeSet<String> = if state_path.is_file() {
            fs::read_to_string(&state_path)
                .ok()
                .and_then(|s| serde_json::from_str::<BTreeSet<String>>(&s).ok())
                .unwrap_or_default()
        } else {
            BTreeSet::new()
        };
        Self {
            profile_skills_dir,
            workspace_skills_dir: workspace_skills_dir.to_path_buf(),
            state_path,
            disabled_ids: Mutex::new(disabled),
        }
    }

    pub fn list_skills(&self) -> Vec<V5SkillRecord> {
        let disabled = self.disabled_ids.lock().clone();
        let mut out = Vec::new();
        scan_dir_skills(&self.workspace_skills_dir, "workspace", &disabled, &mut out);
        scan_dir_skills(&self.profile_skills_dir, "profile", &disabled, &mut out);
        out.sort_by(|a, b| a.skill_id.cmp(&b.skill_id));
        out
    }

    pub fn set_enabled(&self, skill_id: &str, enabled: bool) -> Result<bool, String> {
        let mut disabled = self.disabled_ids.lock();
        if enabled {
            disabled.remove(skill_id);
        } else {
            disabled.insert(skill_id.to_string());
        }
        persist_disabled(&self.state_path, &disabled)?;
        Ok(enabled)
    }

    pub fn install_declarative_skill(
        &self,
        skill_id: &str,
        name: &str,
        description: &str,
        instructions: &str,
        triggers: Vec<String>,
        permissions: Vec<String>,
    ) -> Result<V5SkillRecord, String> {
        validate_skill_id(skill_id)?;
        let proposal = SkillProposal {
            skill_id: skill_id.to_string(),
            name: sanitize_frontmatter_scalar(name),
            description: sanitize_frontmatter_scalar(description),
            instructions: instructions.to_string(),
            triggers: triggers.into_iter().map(|t| sanitize_frontmatter_scalar(&t)).collect(),
            permissions: permissions.into_iter().map(|p| sanitize_frontmatter_scalar(&p)).collect(),
            worker_script: None,
        };
        let report = self.analyze_skill_proposal(&proposal);
        if !report.safe_to_proceed {
            return Err(format!(
                "Skill validation rejected '{}': {}",
                proposal.skill_id,
                report.blockers.join("; ")
            ));
        }
        let dir = self.profile_skills_dir.join(skill_id);
        fs::create_dir_all(&dir).map_err(|e| format!("Failed creating skill directory: {e}"))?;
        let md_path = dir.join("SKILL.md");
        let trig_csv = proposal.triggers.join(", ");
        let perm_csv = proposal.permissions.join(", ");
        let content = format!(
            "---\nname: {}\ndescription: {}\ntriggers: [{}]\npermissions: [{}]\n---\n\n{}\n",
            proposal.name,
            proposal.description,
            trig_csv,
            perm_csv,
            instructions.trim()
        );
        fs::write(&md_path, content).map_err(|e| format!("Failed writing SKILL.md: {e}"))?;
        self.set_enabled(skill_id, true)?;
        self.list_skills()
            .into_iter()
            .find(|s| s.skill_id == skill_id)
            .ok_or_else(|| "Installed skill not readable after save".to_string())
    }

    pub fn delete_profile_skill(&self, skill_id: &str) -> Result<bool, String> {
        validate_skill_id(skill_id)?;
        let dir = self.profile_skills_dir.join(skill_id);
        let json_path = self.profile_skills_dir.join(format!("{skill_id}.json"));
        let mut removed = false;
        if dir.is_dir() {
            fs::remove_dir_all(&dir).map_err(|e| format!("Failed deleting skill dir: {e}"))?;
            removed = true;
        }
        if json_path.is_file() {
            fs::remove_file(&json_path).map_err(|e| format!("Failed deleting skill json: {e}"))?;
            removed = true;
        }
        if removed {
            let mut disabled = self.disabled_ids.lock();
            disabled.remove(skill_id);
            let _ = persist_disabled(&self.state_path, &disabled);
        }
        Ok(removed)
    }

    /// Returns instructions for enabled declarative skills whose triggers match `user_msg` (or have no trigger restriction).
    pub fn active_prompt_instructions(&self, user_msg: &str) -> Vec<String> {
        let lower = user_msg.to_ascii_lowercase();
        self.list_skills()
            .into_iter()
            .filter(|s| s.enabled && !s.instructions.trim().is_empty())
            .filter(|s| {
                s.triggers.is_empty()
                    || s.triggers
                        .iter()
                        .any(|t| !t.trim().is_empty() && lower.contains(&t.to_ascii_lowercase()))
            })
            .map(|s| format!("[Skill: {}]\n{}", s.name, s.instructions.trim()))
            .take(5)
            .collect()
    }

    /// Run static security/permission/template inspection on a proposed skill before approval.
    pub fn analyze_skill_proposal(&self, proposal: &SkillProposal) -> SkillStaticAnalysisReport {
        let mut blockers = Vec::new();
        let mut warnings = Vec::new();
        let mut unknown_permissions = Vec::new();

        if let Err(e) = validate_skill_id(&proposal.skill_id) {
            blockers.push(e);
        }
        if proposal.name.trim().is_empty() || proposal.description.trim().is_empty() {
            blockers.push("Skill proposal requires non-empty name and description.".to_string());
        }
        for p in &proposal.permissions {
            let norm = p.trim().to_ascii_lowercase();
            if norm == "*" || norm == "all" || norm == "admin" || norm == "root" {
                blockers.push(format!("Wildcard/privileged permission '{p}' is forbidden."));
            } else if !KNOWN_SKILL_PERMISSIONS.contains(&norm.as_str()) {
                unknown_permissions.push(p.clone());
                blockers.push(format!("Unknown skill permission scope '{p}'."));
            }
        }
        if let Some(script) = proposal.worker_script.as_deref() {
            let lower = script.to_ascii_lowercase();
            for pat in [
                "eval(",
                "exec(",
                "os.system",
                "subprocess",
                "ctypes",
                "__import__",
                "socket.",
                "urllib.request",
                "shutil.rmtree",
            ] {
                if lower.contains(pat) {
                    blockers.push(format!(
                        "Unsafe primitive '{pat}' blocked by skill static analyzer."
                    ));
                }
            }
            if !script.contains("def run(") && !script.contains("def handle(") {
                warnings.push("Worker template lacks standard 'def run(...)' entrypoint.".to_string());
            }
        }

        SkillStaticAnalysisReport {
            skill_id: proposal.skill_id.clone(),
            safe_to_proceed: blockers.is_empty(),
            blockers,
            warnings,
            requested_permissions: proposal.permissions.clone(),
            unknown_permissions,
        }
    }

    /// Stage or install a dynamic skill strictly AFTER static validation, template verification,
    /// and explicit operator confirmation (`operator_approved == true`).
    pub fn create_validated_skill(
        &self,
        proposal: SkillProposal,
        operator_approved: bool,
    ) -> Result<serde_json::Value, String> {
        let report = self.analyze_skill_proposal(&proposal);
        if !report.safe_to_proceed {
            return Err(format!(
                "Skill static analysis rejected '{}': {}",
                proposal.skill_id,
                report.blockers.join("; ")
            ));
        }
        if !operator_approved {
            let staged_dir = self.profile_skills_dir.join(".staged");
            fs::create_dir_all(&staged_dir)
                .map_err(|e| format!("Failed creating staged skills dir: {e}"))?;
            let staged_path = staged_dir.join(format!("{}.json", proposal.skill_id));
            let body = serde_json::to_string_pretty(&serde_json::json!({
                "proposal": proposal,
                "static_analysis": report,
            }))
            .map_err(|e| e.to_string())?;
            fs::write(&staged_path, body).map_err(|e| e.to_string())?;
            return Ok(serde_json::json!({
                "status": "PENDING_APPROVAL",
                "staged_path": staged_path,
                "static_analysis": report,
            }));
        }

        let rec = self.install_declarative_skill(
            &proposal.skill_id,
            &proposal.name,
            &proposal.description,
            &proposal.instructions,
            proposal.triggers.clone(),
            proposal.permissions.clone(),
        )?;
        Ok(serde_json::json!({
            "status": "INSTALLED",
            "skill": rec,
            "static_analysis": report,
        }))
    }

    /// Enforce that `skill_id`'s declared `permissions` cover `tool_name`.
    pub fn check_tool_permission(&self, skill_id: &str, tool_name: &str) -> Result<(), String> {
        let skill = self
            .list_skills()
            .into_iter()
            .find(|s| s.skill_id == skill_id)
            .ok_or_else(|| format!("Unknown skill '{skill_id}'."))?;
        if !skill.enabled {
            return Err(format!("Skill '{skill_id}' is disabled."));
        }
        if skill.permissions.is_empty() {
            return Err(format!(
                "Skill '{skill_id}' has no declared permissions (least-privilege fail closed)."
            ));
        }
        let required_perm = required_permission_for_tool(tool_name);
        let read_only_grant = matches!(
            required_perm,
            "read_workspace" | "web_search" | "browser_read" | "connector_read"
        );
        if skill.permissions.iter().any(|p| {
            p.eq_ignore_ascii_case(required_perm)
                || (read_only_grant && p.eq_ignore_ascii_case("read_only"))
        }) {
            Ok(())
        } else {
            Err(format!(
                "Skill '{skill_id}' lacks declared permission '{required_perm}' required by '{tool_name}'."
            ))
        }
    }
}

fn sanitize_frontmatter_scalar(raw: &str) -> String {
    raw.replace(['\r', '\n'], " ")
        .replace("---", "-")
        .trim()
        .to_string()
}

fn required_permission_for_tool(tool_name: &str) -> &'static str {
    let l = tool_name.to_ascii_lowercase();
    if l.starts_with("web_") || l == "fetch_webpage" {
        "web_search"
    } else if l.starts_with("browser_") || l.starts_with("browser.") {
        "browser_read"
    } else if l.starts_with("py.") {
        "python_document"
    } else if l.starts_with("conn.") {
        if l.contains("create_")
            || l.contains("send_")
            || l.contains("post_")
            || l.contains("upload_")
            || l.contains("delete_")
            || l.contains("update_")
        {
            "connector_write"
        } else {
            "connector_read"
        }
    } else if l.contains("write")
        || l.contains("edit")
        || l.contains("delete")
        || l.contains("create_file")
        || l.contains("create_directory")
        || l.contains("create_office")
        || l.contains("create_excel")
        || l.contains("move_path")
        || l.contains("copy_path")
        || l.contains("extract_zip")
        || l.contains("compress_folder")
        || l.starts_with("save_")
    {
        "write_workspace"
    } else {
        "read_workspace"
    }
}

fn validate_skill_id(skill_id: &str) -> Result<(), String> {
    let trimmed = skill_id.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(
            "skill_id must be 1..64 ASCII alphanumeric, hyphen, or underscore characters"
                .to_string(),
        );
    }
    Ok(())
}

fn scan_dir_skills(
    base_dir: &Path,
    scope: &str,
    disabled: &BTreeSet<String>,
    out: &mut Vec<V5SkillRecord>,
) {
    let Ok(entries) = fs::read_dir(base_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let md = path.join("SKILL.md");
            if md.is_file() {
                if let Some(id) = path.file_name().and_then(|n| n.to_str()) {
                    if let Ok(raw) = fs::read_to_string(&md) {
                        let rec =
                            parse_skill_markdown(id, scope, &md, &raw, !disabled.contains(id));
                        out.push(rec);
                    }
                }
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("json") {
            let fname = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown");
            if fname == "disabled_skills" {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(&path) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    let name = val
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(fname)
                        .to_string();
                    let description = val
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let triggers: Vec<String> = val
                        .get("triggers")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let instructions = val
                        .get("instructions")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    out.push(V5SkillRecord {
                        skill_id: fname.to_string(),
                        name,
                        description,
                        kind: SkillKind::ToolBundle,
                        source_scope: scope.to_string(),
                        path: path.to_string_lossy().to_string(),
                        enabled: !disabled.contains(fname),
                        triggers,
                        permissions: Vec::new(),
                        instructions,
                        worker_id: None,
                    });
                }
            }
        }
    }
}

fn parse_skill_markdown(
    skill_id: &str,
    scope: &str,
    path: &Path,
    raw: &str,
    enabled: bool,
) -> V5SkillRecord {
    let mut name = skill_id.to_string();
    let mut description = String::new();
    let mut triggers = Vec::new();
    let mut permissions = Vec::new();
    let mut body = raw.to_string();

    if let Some(rest) = raw.strip_prefix("---") {
        if let Some(end_idx) = rest.find("---") {
            let fm = &rest[..end_idx];
            body = rest[end_idx + 3..].trim().to_string();
            for line in fm.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim().to_ascii_lowercase();
                    let val = v.trim();
                    match key.as_str() {
                        "name" if !val.is_empty() => name = val.trim_matches('"').to_string(),
                        "description" => description = val.trim_matches('"').to_string(),
                        "triggers" => {
                            triggers = parse_inline_list(val);
                        }
                        "permissions" => {
                            permissions = parse_inline_list(val);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    V5SkillRecord {
        skill_id: skill_id.to_string(),
        name,
        description,
        kind: SkillKind::DeclarativePrompt,
        source_scope: scope.to_string(),
        path: path.to_string_lossy().to_string(),
        enabled,
        triggers,
        permissions,
        instructions: body,
        worker_id: None,
    }
}

fn parse_inline_list(raw: &str) -> Vec<String> {
    raw.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn persist_disabled(path: &Path, disabled: &BTreeSet<String>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed creating skills dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(disabled)
        .map_err(|e| format!("Failed serializing disabled skills: {e}"))?;
    fs::write(path, json).map_err(|e| format!("Failed writing disabled skills state: {e}"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn static_analyzer_blocks_unsafe_scripts_and_wildcards_and_enforces_permissions() {
        let dir = tempdir().unwrap();
        let mgr = SkillsManager::open(dir.path(), &dir.path().join("ws"));

        // 1. Rejects subprocess/eval/wildcard permission proposals
        let unsafe_prop = SkillProposal {
            skill_id: "evil_skill".into(),
            name: "Bad".into(),
            description: "Exec".into(),
            instructions: "Run shell".into(),
            triggers: vec![],
            permissions: vec!["*".into()],
            worker_script: Some("import subprocess\ndef run(): subprocess.Popen(['calc'])".into()),
        };
        assert!(mgr.create_validated_skill(unsafe_prop, true).is_err());

        // 2. Stages unapproved safe skill and installs on explicit approval
        let safe_prop = SkillProposal {
            skill_id: "research_brief".into(),
            name: "Research Brief".into(),
            description: "Summarize web pages cleanly".into(),
            instructions: "Cite URLs honestly.".into(),
            triggers: vec!["research".into()],
            permissions: vec!["web_search".into()],
            worker_script: None,
        };
        let staged = mgr.create_validated_skill(safe_prop.clone(), false).unwrap();
        assert_eq!(staged["status"], serde_json::json!("PENDING_APPROVAL"));

        let installed = mgr.create_validated_skill(safe_prop, true).unwrap();
        assert_eq!(installed["status"], serde_json::json!("INSTALLED"));

        // 3. Enforceable skill permission check blocks undeclared write_workspace / connector_write
        assert!(mgr.check_tool_permission("research_brief", "web_search").is_ok());
        assert!(mgr
            .check_tool_permission("research_brief", "conn.gmail.send_message")
            .is_err());
    }
}
