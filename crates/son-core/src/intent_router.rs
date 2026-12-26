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

/// Normalize benign politeness/temporal wrappers around read-only single-intent commands
/// without touching conversational or multi-clause prompts.
fn normalize_readonly_command(lower: &str) -> String {
    let mut s = lower
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .trim()
        .to_string();
    for prefix in [
        "please ",
        "can you please ",
        "could you please ",
        "can you ",
        "could you ",
        "hey son ",
        "son ",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
        }
    }
    for suffix in [
        " right now",
        " please",
        " for me",
        " currently",
        " now",
        " asap",
    ] {
        if let Some(rest) = s.strip_suffix(suffix) {
            s = rest.trim().to_string();
        }
    }
    s
}

impl IntentRouter {
    /// Classify `input` deterministically into `Command`, `Complex`, or `Chat`.
    pub fn classify(input: &str) -> IntentClassification {
        let trimmed = input.trim();
        let lower = trimmed.to_ascii_lowercase();
        let norm_cmd = normalize_readonly_command(&lower);

        // Fast-path deterministic tool matches (0 LLM latency).
        if matches!(
            norm_cmd.as_str(),
            "list open windows"
                | "list windows"
                | "show open windows"
                | "what windows are open"
                | "which windows are open"
        ) {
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
            norm_cmd.as_str(),
            "system info"
                | "get system info"
                | "show system info"
                | "system status"
                | "get system status"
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

        if matches!(
            norm_cmd.as_str(),
            "git status" | "check git status" | "show git status"
        ) {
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
            norm_cmd.as_str(),
            "list docker containers" | "show docker containers" | "docker status" | "docker ps"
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
            .map(|s| s.trim().trim_end_matches(['.', '!', '?']).trim())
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
        if let Some(fast) = classify_hindi_hinglish_fast_path(input, &lower) {
            return fast;
        }
        if contains_trilingual_task_marker(input, &lower) {
            return IntentClassification {
                intent: IntentType::Complex,
                confidence: 0.86,
                direct_tool: None,
                direct_args: serde_json::Value::Null,
                needs_memory: true,
                needs_tools: true,
                reason: "Matched Hindi/Hinglish task or PC-control phrase".to_string(),
            };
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
                || lower.contains("my ")
                || lower.contains("mera ")
                || lower.contains("meri ")
                || lower.contains("mere ")
                || lower.contains("yaad")
                || input.contains("मेरा")
                || input.contains("मेरी")
                || input.contains("याद"),
            needs_tools: false,
            reason: "Conversational request".to_string(),
        }
    }
}

/// Resolves unambiguous Hindi & Hinglish single-intent PC commands into direct native tools.
fn classify_hindi_hinglish_fast_path(input: &str, lower: &str) -> Option<IntentClassification> {
    if lower == "khuli windows"
        || lower == "khuli windows dikhao"
        || lower == "khule windows dikhao"
        || input.trim() == "खुली विंडो दिखाओ"
    {
        return Some(IntentClassification {
            intent: IntentType::Command,
            confidence: 0.96,
            direct_tool: Some("list_open_windows".to_string()),
            direct_args: serde_json::json!({}),
            needs_memory: false,
            needs_tools: true,
            reason: "Direct Hinglish/Hindi open windows command".to_string(),
        });
    }

    if lower == "system status"
        || lower == "pc status"
        || lower == "laptop status"
        || lower == "system info dikhao"
        || input.trim() == "सिस्टम जानकारी दिखाओ"
    {
        return Some(IntentClassification {
            intent: IntentType::Command,
            confidence: 0.95,
            direct_tool: Some("get_system_info".to_string()),
            direct_args: serde_json::json!({}),
            needs_memory: false,
            needs_tools: true,
            reason: "Direct Hinglish/Hindi system telemetry command".to_string(),
        });
    }

    // Parse simple `"<app> kholo"`, `"<app> open karo"`, `"<app> chalu karo"`, or `"<app> खोलो"`
    // when free of URLs, paths, or multi-clause conjunctions ("aur", "and", "phir").
    let trimmed = input.trim();
    let suffix_target = [
        " kholo",
        " khol do",
        " open karo",
        " chalu karo",
        " start karo",
        " launch karo",
    ]
    .into_iter()
    .find_map(|suf| lower.strip_suffix(suf))
    .map(str::trim)
    .or_else(|| trimmed.strip_suffix(" खोलो").map(str::trim));

    if let Some(raw_app) = suffix_target {
        let app = raw_app
            .trim_start_matches("please ")
            .trim_start_matches("zara ")
            .trim_start_matches("bhai ")
            .trim_start_matches("mera ")
            .trim();
        let word_count = app.split_whitespace().count();
        let is_compound = app.contains("://")
            || app.contains('\\')
            || app.contains('/')
            || app.contains(" aur ")
            || app.contains(" and ")
            || app.contains(" phir ")
            || app.contains(".com");
        if !app.is_empty() && word_count <= 3 && !is_compound {
            // Map Devanagari common app aliases gently or forward clean Latin name
            let mapped = match app {
                "नोटपैड" => "notepad",
                "कैलकुलेटर" => "calculator",
                "क्रोम" => "chrome",
                "ब्राउज़र" | "ब्राउजर" => "edge",
                "ओपेरा" => "opera",
                other => other,
            };
            return Some(IntentClassification {
                intent: IntentType::Command,
                confidence: 0.94,
                direct_tool: Some("open_application".to_string()),
                direct_args: serde_json::json!({ "name": mapped }),
                needs_memory: false,
                needs_tools: true,
                reason: "Direct Hinglish/Hindi application launch".to_string(),
            });
        }
    }

    None
}

/// Detects Hindi (Devanagari) & Romanized Hinglish commands that require PC, browser, or automation tools.
fn contains_trilingual_task_marker(input: &str, lower: &str) -> bool {
    let hinglish_markers = [
        "kholo",
        "khol do",
        "band karo",
        "close karo",
        "chalu karo",
        "shuru karo",
        "banao",
        "likho",
        "likh do",
        "bhejo",
        "padho",
        "dekho",
        "dhoondo",
        "dhundo",
        "search karo",
        "check karo",
        "awaz",
        "aawaz",
        "awaaz",
        "mute karo",
        "unmute",
        "brightness",
        "roshni",
        "chamak",
        "gaana",
        "gana",
        "play karo",
        "pause karo",
        "rok do",
        "agla",
        "pichla",
        "lock karo",
        "pc lock",
        "sleep karo",
        "restart karo",
        "shutdown",
        "screen dekho",
        "routine",
        "automate",
        "automation",
        "schedule",
        "reminder",
        "yaad dilao",
        "har roz",
        "har subah",
        "subah ",
        "ghante",
        "baje ",
        "scroll",
        "click",
        "hotkey",
        "shortcut",
        "minimize",
        "maximize",
        "restore window",
        "switch window",
        "window badlo",
        "installed app",
        "apps dikhao",
    ];
    if hinglish_markers.iter().any(|k| lower.contains(k)) {
        return true;
    }

    let hindi_markers = [
        "खोलो",
        "बंद करो",
        "चालू करो",
        "आवाज़",
        "आवाज",
        "वॉल्यूम",
        "म्यूट",
        "रोशनी",
        "चमक",
        "लॉक",
        "स्क्रीन",
        "तस्वीर",
        "गाना",
        "म्यूजिक",
        "रोको",
        "चलाओ",
        "रूटीन",
        "रिमाइंडर",
        "याद दिलाओ",
        "रोज़",
        "रोज",
        "ऑटोमेशन",
        "विंडो",
        "फोल्डर",
        "फाइल",
        "बैटरी",
        "स्क्रॉल",
        "क्लिक",
        "लिखो",
        "खोजो",
        "दिखाओ",
        "बनाओ",
    ];
    hindi_markers.iter().any(|k| input.contains(k))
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

    #[test]
    fn routes_hindi_and_hinglish_pc_and_automation_requests_to_tools() {
        let launch_hinglish = IntentRouter::classify("bhai notepad kholo");
        assert_eq!(launch_hinglish.intent, IntentType::Command);
        assert_eq!(launch_hinglish.direct_tool.as_deref(), Some("open_application"));
        assert_eq!(launch_hinglish.direct_args["name"], "notepad");

        let launch_hindi = IntentRouter::classify("नोटपैड खोलो");
        assert_eq!(launch_hindi.intent, IntentType::Command);
        assert_eq!(launch_hindi.direct_tool.as_deref(), Some("open_application"));
        assert_eq!(launch_hindi.direct_args["name"], "notepad");

        let compound_hinglish = IntentRouter::classify("youtube kholo aur lofi gaana chalao");
        assert_eq!(compound_hinglish.intent, IntentType::Complex);
        assert!(compound_hinglish.needs_tools);

        let vol_hinglish = IntentRouter::classify("awaz kam karo aur mute karo");
        assert!(vol_hinglish.needs_tools);

        let routine_hindi = IntentRouter::classify("रोज सुबह 9 बजे मेरा सिस्टम चेक करने का रूटीन बनाओ");
        assert!(routine_hindi.needs_tools);
    }
}
