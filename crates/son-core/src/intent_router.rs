//! Deterministic sub-millisecond intent classifier for fast-path routing and tool gating.
//!
//! Role in SON architecture:
//! - First stage inside `SonOrchestrator::process_request`: inspects the raw user message
//!   to decide between zero-LLM `Command` execution, tool-enabled `Complex` ReAct reasoning,
//!   or pure conversational `Chat`.
//! - Avoids spinning up an 8B local LLM for deterministic desktop commands (`system info`,
//!   `list open windows`, `git status`, `docker ps`, simple `open <app>`).
//!
//! Crucial invariants:
//! - The `open <app>` / `launch <app>` fast-path strictly rejects URLs, file paths, or
//!   multi-clause requests (> 3 words) so complex tasks like "open youtube and search..."
//!   fall through to `Complex` with full LLM + browser/tool planning.

use serde::{Deserialize, Serialize};

/// Coarse routing category deciding fast-path execution vs. LLM ReAct loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentType {
    Command,
    Chat,
    Complex,
}

/// Result of `IntentRouter::classify`, including optional fast-path tool binding and capability flags.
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
    /// Classify `input` deterministically into `Command`, `Complex`, or `Chat`.
    pub fn classify(input: &str) -> IntentClassification {
        let trimmed = input.trim();
        let lower = trimmed.to_ascii_lowercase();

        // Fast-path deterministic tool matches (0 LLM latency).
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

        // Keyword scan: enable tools + semantic memory whenever the request implies OS, file, web, or memory ops.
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
            "serch",
            "web",
            "website",
            "url",
            "http",
            "browser",
            "youtube",
            "google",
            "browse",
            "open ",
            "launch ",
            "play ",
            "weather",
            "news",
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
            "terminal",
            "powershell",
            "cpu",
            "ram",
            "gpu",
            "battery",
            "volume",
            "mute",
            "clipboard",
            "read ",
            "write ",
            "create ",
            "delete ",
            "find ",
            "list ",
            "run ",
            "check ",
            "click ",
            "type ",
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

        // Default conversational path: skip tools, but still fetch memory on recall-style prompts.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enables_tools_for_natural_web_and_youtube_queries_with_typos() {
        let cls =
            IntentRouter::classify("can you open youtube and serch on it dhruv rathee videos");
        assert_eq!(cls.intent, IntentType::Complex);
        assert!(cls.needs_tools);
        assert!(cls.needs_memory);
    }
}
