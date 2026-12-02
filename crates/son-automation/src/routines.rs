use chrono::Local;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_execution::{ExecutionContext, ExecutionRouter, ExecutionStatus};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum RoutineError {
    #[error("Routine '{0}' not found")]
    NotFound(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineStep {
    pub tool: String,
    #[serde(default)]
    pub args: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineDefinition {
    pub description: String,
    #[serde(default)]
    pub steps: Vec<RoutineStep>,
}

/// Manages named tool-call routines (`config/routines.json`) routed strictly through `ExecutionRouter`.
#[derive(Debug)]
pub struct RoutineManager {
    path: PathBuf,
    routines: RwLock<BTreeMap<String, RoutineDefinition>>,
}

impl RoutineManager {
    pub fn load(path: impl AsRef<Path>) -> Self {
        let p = path.as_ref().to_path_buf();
        let initial = fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path: p,
            routines: RwLock::new(initial),
        }
    }

    fn save(&self) -> Result<(), RoutineError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let guard = self.routines.read();
        let body = serde_json::to_string_pretty(&*guard)?;
        fs::write(&self.path, body)?;
        Ok(())
    }

    pub fn list(&self) -> BTreeMap<String, RoutineDefinition> {
        self.routines.read().clone()
    }

    pub fn upsert(
        &self,
        name: &str,
        description: &str,
        steps: Vec<RoutineStep>,
    ) -> Result<(), RoutineError> {
        self.routines.write().insert(
            name.trim().to_string(),
            RoutineDefinition {
                description: description.to_string(),
                steps,
            },
        );
        self.save()
    }

    pub fn delete(&self, name: &str) -> Result<bool, RoutineError> {
        let removed = self.routines.write().remove(name).is_some();
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    pub async fn run_routine(
        &self,
        name: &str,
        router: &ExecutionRouter,
        ctx: &ExecutionContext,
    ) -> Result<Vec<Value>, RoutineError> {
        let def = self
            .routines
            .read()
            .get(name)
            .cloned()
            .ok_or_else(|| RoutineError::NotFound(name.to_string()))?;

        let mut step_results = Vec::with_capacity(def.steps.len());
        for step in def.steps {
            let res = router.route(&step.tool, step.args, ctx).await;
            let stop = res.status == ExecutionStatus::Denied
                || res.status == ExecutionStatus::PendingApproval;
            step_results.push(json!({
                "tool": step.tool,
                "status": res.status,
                "output": res.output,
                "error": res.error,
                "approval_id": res.approval_id,
            }));
            if stop {
                break;
            }
        }
        Ok(step_results)
    }
}

/// Exact WPF `data/automations.json` item schema preserved for thin UI binding over Named Pipe IPC.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct DesktopAutomationItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub trigger: String,
    pub is_active: bool,
    pub last_run: String,
    pub next_run: String,
    pub status: String,
    pub command: String,
    #[serde(default)]
    pub steps: Vec<String>,
}

/// Persistent desktop automation store replacing direct PowerShell spawning in `AutomationViewModel.cs`.
#[derive(Debug)]
pub struct DesktopAutomationStore {
    path: PathBuf,
    items: RwLock<Vec<DesktopAutomationItem>>,
}

impl DesktopAutomationStore {
    pub fn load(path: impl AsRef<Path>) -> Self {
        let p = path.as_ref().to_path_buf();
        let loaded: Vec<DesktopAutomationItem> = fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path: p,
            items: RwLock::new(loaded),
        }
    }

    fn save(&self) -> Result<(), RoutineError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let guard = self.items.read();
        fs::write(&self.path, serde_json::to_string_pretty(&*guard)?)?;
        Ok(())
    }

    pub fn list(&self) -> Vec<DesktopAutomationItem> {
        self.items.read().clone()
    }

    pub fn create(
        &self,
        name: String,
        description: String,
        trigger: String,
        command: String,
        steps: Vec<String>,
    ) -> Result<DesktopAutomationItem, RoutineError> {
        let item = DesktopAutomationItem {
            id: Uuid::new_v4().simple().to_string(),
            name,
            description,
            next_run: trigger.clone(),
            trigger,
            is_active: true,
            last_run: "Not run yet".to_string(),
            status: "Ready".to_string(),
            command,
            steps,
        };
        self.items.write().push(item.clone());
        self.save()?;
        Ok(item)
    }

    pub fn toggle(&self, id: &str) -> Result<Option<DesktopAutomationItem>, RoutineError> {
        let updated = {
            let mut guard = self.items.write();
            if let Some(item) = guard.iter_mut().find(|i| i.id == id) {
                item.is_active = !item.is_active;
                item.status = if item.is_active { "Ready" } else { "Paused" }.to_string();
                Some(item.clone())
            } else {
                None
            }
        };
        if updated.is_some() {
            self.save()?;
        }
        Ok(updated)
    }

    pub fn delete(&self, id: &str) -> Result<bool, RoutineError> {
        let removed = {
            let mut guard = self.items.write();
            let before = guard.len();
            guard.retain(|i| i.id != id);
            guard.len() < before
        };
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    pub fn mark_run(&self, id: &str, status: &str) -> Result<(), RoutineError> {
        {
            let mut guard = self.items.write();
            if let Some(item) = guard.iter_mut().find(|i| i.id == id) {
                item.last_run = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
                item.status = status.to_string();
            }
        }
        self.save()
    }
}
