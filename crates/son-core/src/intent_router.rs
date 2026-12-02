use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentType {
    Command,
    Chat,
    Complex,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntentClassification {
    pub intent: IntentType,
    pub confidence: f32,
    pub direct_tool: Option<String>,
    pub direct_args: serde_json::Value,
    pub needs_memory: bool,
    pub needs_tools: bool,
    pub reason: String,
}

/// Sub-millisecond rule/heuristic intent classifier replicating Python `core/intent_router.py`.
/// Routes unambiguous deterministic commands ("open notepad", "list windows", "system info",
/// "git status", "docker containers") straight to Tier 1/2 execution without touching an 8B LLM.
#[derive(Debug, Default)]
pub struct IntentRouter;

impl IntentRouter {
    pub fn classify(input: &str) -> IntentClassification {
        let trimmed = input.trim();
        let lower = trimmed.to_ascii_lowercase();

        if lower == "list open windows" || lower == "list windows" || lower == "show open windows" {
            return IntentClassification {
                intent: IntentType::Command,
                confidence: 0.98,
                direct_tool: Some("list_open_windows".to_string()),
                direct_args: serde_json::json!({}),
                needs_memory: false,
                needs_tools: true,
                reason: "Direct Tier 1 window enumeration".to_string(),
            };
        }

        if matches!(
            lower.as_str(),
            "system info"
                | "get system info"
                | "system status"
                | "hardware status"
                | "cpu ram status"
        ) {
            return IntentClassification {
                intent: IntentType::Command,
                confidence: 0.98,
                direct_tool: Some("get_system_info".to_string()),
                direct_args: serde_json::json!({}),
                needs_memory: false,
                needs_tools: true,
                reason: "Direct Tier 1 hardware telemetry".to_string(),
            };
        }

        if lower == "git status" || lower == "check git status" {
            return IntentClassification {
                intent: IntentType::Command,
                confidence: 0.96,
                direct_tool: Some("git_status".to_string()),
                direct_args: serde_json::json!({}),
                needs_memory: false,
                needs_tools: true,
                reason: "Direct Tier 2 git status".to_string(),
            };
        }

        if matches!(
            lower.as_str(),
            "list docker containers" | "docker status" | "docker ps"
        ) {
            return IntentClassification {
                intent: IntentType::Command,
                confidence: 0.96,
                direct_tool: Some("docker_list_containers".to_string()),
                direct_args: serde_json::json!({ "all_containers": true }),
                needs_memory: false,
                needs_tools: true,
                reason: "Direct Tier 2 docker ps".to_string(),
            };
        }

        if let Some(app_name) = lower
            .strip_prefix("open ")
            .or_else(|| lower.strip_prefix("launch "))
            .map(str::trim)
        {
            // Keep fast-path strictly for clean single/two-word application names
            let word_count = app_name.split_whitespace().count();
            if !app_name.is_empty()
                && word_count <= 3
                && !app_name.contains("http")
                && !app_name.contains('.')
                && !app_name.contains('\\')
                && !app_name.contains('/')
            {
                return IntentClassification {
                    intent: IntentType::Command,
                    confidence: 0.9,
                    direct_tool: Some("open_application".to_string()),
                    direct_args: serde_json::json!({ "name": app_name }),
                    needs_memory: false,
                    needs_tools: true,
                    reason: format!("Direct Tier 1 app launch: '{app_name}'"),
                };
            }
        }

        let complex_markers = [
            "excel",
            "xlsx",
            "word",
            "docx",
            "powerpoint",
            "pptx",
            "file",
            "folder",
            "zip",
            "search",
            "web",
            "browser",
            "docker",
            "git",
            "vscode",
            "screenshot",
            "screen",
            "whatsapp",
            "remember",
            "memory",
            "routine",
            "automation",
            "code",
            "window",
            "process",
            "minimize",
            "maximize",
            "snap",
            "close",
        ];
        if complex_markers.iter().any(|k| lower.contains(k)) {
            return IntentClassification {
                intent: IntentType::Complex,
                confidence: 0.85,
                direct_tool: None,
                direct_args: serde_json::Value::Null,
                needs_memory: true,
                needs_tools: true,
                reason: "Task mentions tools, files, OS actions, or memory".to_string(),
            };
        }

        IntentClassification {
            intent: IntentType::Chat,
            confidence: 0.8,
            direct_tool: None,
            direct_args: serde_json::Value::Null,
            needs_memory: lower.contains("recall")
                || lower.contains("who")
                || lower.contains("my "),
            needs_tools: false,
            reason: "Conversational request".to_string(),
        }
    }
}
