// SON.Desktop/Models/ComputerUseModels.cs — Typed DTOs for SON V4.1 Browser & Multi-App Computer Use IPC
//
// Architectural role in SON.Desktop:
//   - Defines JSON-mapped DTOs for managed browser sessions, tabs, safety-wrapped DOM/accessibility observations,
//     visible desktop windows, UI Automation (UIA) element inspection, and window capture results.
using System.Collections.Generic;
using System.Text.Json.Serialization;

namespace SON.Desktop.Models
{
    /// <summary>Detected local browser binary available for managed automation sessions.</summary>
    public class InstalledBrowserDto
    {
        [JsonPropertyName("kind")]
        public string Kind { get; set; } = string.Empty;

        [JsonPropertyName("display_name")]
        public string DisplayName { get; set; } = string.Empty;

        [JsonPropertyName("executable_path")]
        public string ExecutablePath { get; set; } = string.Empty;
    }

    /// <summary>Active or persisted managed browser session tracked by the backend.</summary>
    public class BrowserSessionDto
    {
        [JsonPropertyName("session_id")]
        public string SessionId { get; set; } = string.Empty;

        [JsonPropertyName("browser_kind")]
        public string BrowserKind { get; set; } = "chrome";

        [JsonPropertyName("profile_dir")]
        public string ProfileDir { get; set; } = string.Empty;

        [JsonPropertyName("is_persistent")]
        public bool IsPersistent { get; set; }

        [JsonPropertyName("pid")]
        public uint Pid { get; set; }

        [JsonPropertyName("state")]
        public string State { get; set; } = "active";

        [JsonPropertyName("active_tab_id")]
        public string? ActiveTabId { get; set; }

        [JsonPropertyName("current_url")]
        public string? CurrentUrl { get; set; }

        [JsonPropertyName("tab_count")]
        public int TabCount { get; set; }

        public string DisplaySummary =>
            $"[{BrowserKind.ToUpperInvariant()}] {SessionId} · {State} · {TabCount} tab(s)";

        public string SafeUrlText => string.IsNullOrWhiteSpace(CurrentUrl) ? "about:blank" : CurrentUrl;
    }

    /// <summary>Open tab within a managed <see cref="BrowserSessionDto"/>.</summary>
    public class BrowserTabDto
    {
        [JsonPropertyName("tab_id")]
        public string TabId { get; set; } = string.Empty;

        [JsonPropertyName("title")]
        public string Title { get; set; } = string.Empty;

        [JsonPropertyName("url")]
        public string Url { get; set; } = string.Empty;

        [JsonPropertyName("is_active")]
        public bool IsActive { get; set; }

        public string DisplayLabel => $"{(IsActive ? "[ACTIVE] " : "")}{(string.IsNullOrWhiteSpace(Title) ? "Untitled" : Title)} — {Url}";
    }

    /// <summary>
    /// Structured DOM/accessibility page observation including prompt-injection and CAPTCHA/MFA safety flags.
    /// </summary>
    public class PageObservationDto
    {
        [JsonPropertyName("session_id")]
        public string SessionId { get; set; } = string.Empty;

        [JsonPropertyName("tab_id")]
        public string TabId { get; set; } = string.Empty;

        [JsonPropertyName("url")]
        public string Url { get; set; } = string.Empty;

        [JsonPropertyName("title")]
        public string Title { get; set; } = string.Empty;

        [JsonPropertyName("visible_text_wrapped")]
        public string VisibleTextWrapped { get; set; } = string.Empty;

        [JsonPropertyName("prompt_injection_detected")]
        public bool PromptInjectionDetected { get; set; }

        [JsonPropertyName("ax_node_count")]
        public int AxNodeCount { get; set; }

        [JsonPropertyName("captcha_or_mfa_detected")]
        public string? CaptchaOrMfaDetected { get; set; }

        public bool HasSafetyWarning => PromptInjectionDetected || !string.IsNullOrEmpty(CaptchaOrMfaDetected);

        public string SafetySummary => CaptchaOrMfaDetected != null
            ? $"HUMAN GATE ({CaptchaOrMfaDetected}) · AX nodes: {AxNodeCount}"
            : PromptInjectionDetected
                ? $"UNTRUSTED WEB CONTENT GUARDED · AX nodes: {AxNodeCount}"
                : $"Isolated DOM Observation · AX nodes: {AxNodeCount}";
    }

    /// <summary>Visible top-level Windows desktop window enumerated for inspection or capture.</summary>
    public class VisibleWindowDto
    {
        [JsonPropertyName("hwnd")]
        public long Hwnd { get; set; }

        [JsonPropertyName("pid")]
        public uint Pid { get; set; }

        [JsonPropertyName("title")]
        public string Title { get; set; } = string.Empty;

        [JsonPropertyName("class_name")]
        public string ClassName { get; set; } = string.Empty;

        public string DisplayLabel => $"{Title} (PID {Pid})";
    }

    /// <summary>Installed desktop application capability entry and its preferred automation adapter.</summary>
    public class AppCapabilityDto
    {
        [JsonPropertyName("app_key")]
        public string AppId { get; set; } = string.Empty;

        [JsonPropertyName("display_name")]
        public string DisplayName { get; set; } = string.Empty;

        [JsonPropertyName("installed")]
        public bool Installed { get; set; }

        [JsonPropertyName("primary_adapter")]
        public string RecommendedAdapter { get; set; } = string.Empty;
    }

    /// <summary>Single Win32 UI Automation element discovered inside an inspected application window.</summary>
    public class WindowUiElementDto
    {
        private string _controlType = string.Empty;

        [JsonPropertyName("name")]
        public string Name { get; set; } = string.Empty;

        [JsonPropertyName("control_type_id")]
        public int ControlTypeId { get; set; }

        [JsonPropertyName("class_name")]
        public string ClassName { get; set; } = string.Empty;

        [JsonPropertyName("control_type")]
        public string ControlType
        {
            get => !string.IsNullOrEmpty(_controlType) ? _controlType : MapControlTypeId(ControlTypeId);
            set => _controlType = value;
        }

        [JsonPropertyName("automation_id")]
        public string AutomationId { get; set; } = string.Empty;

        /// <summary>Maps numeric Win32 UIA ControlType IDs to readable control names when the string name is omitted.</summary>
        private static string MapControlTypeId(int id) => id switch
        {
            50000 => "Button",
            50001 => "Calendar",
            50002 => "CheckBox",
            50003 => "ComboBox",
            50004 => "Edit",
            50005 => "Hyperlink",
            50006 => "Image",
            50007 => "ListItem",
            50008 => "List",
            50009 => "Menu",
            50010 => "MenuBar",
            50011 => "MenuItem",
            50012 => "ProgressBar",
            50013 => "RadioButton",
            50014 => "ScrollBar",
            50015 => "Slider",
            50016 => "Spinner",
            50017 => "StatusBar",
            50018 => "Tab",
            50019 => "TabItem",
            50020 => "Text",
            50021 => "ToolBar",
            50022 => "ToolTip",
            50023 => "Tree",
            50024 => "TreeItem",
            50025 => "Custom",
            50026 => "Group",
            50030 => "Document",
            50032 => "Window",
            50033 => "Pane",
            _ => id > 0 ? $"UIA({id})" : "Control"
        };
    }

    /// <summary>UIA inspection report for a target desktop window.</summary>
    public class WindowInspectionReportDto
    {
        [JsonPropertyName("window")]
        public VisibleWindowDto Window { get; set; } = new();

        [JsonPropertyName("ui_elements")]
        public List<WindowUiElementDto> UiElements { get; set; } = new();

        [JsonPropertyName("element_count")]
        public int ElementCount { get; set; }

        [JsonPropertyName("supports_uia")]
        public bool SupportsUia { get; set; }

        public string SummaryText =>
            $"{Window.Title} · UIA={(SupportsUia ? "Yes" : "No")} · {ElementCount} element(s)";
    }

    /// <summary>Aggregate status payload returned by <c>computer.get_status</c>.</summary>
    public class ComputerUseStatusDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("browser_sessions")]
        public List<BrowserSessionDto> BrowserSessions { get; set; } = new();

        [JsonPropertyName("installed_browsers")]
        public List<InstalledBrowserDto> InstalledBrowsers { get; set; } = new();

        [JsonPropertyName("applications")]
        public List<AppCapabilityDto> Applications { get; set; } = new();

        [JsonPropertyName("windows")]
        public List<VisibleWindowDto> Windows { get; set; } = new();
    }

    /// <summary>Result of capturing a specific application window to an image file.</summary>
    public class ComputerCaptureResultDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("window")]
        public VisibleWindowDto Window { get; set; } = new();

        [JsonPropertyName("image_path")]
        public string ImagePath { get; set; } = string.Empty;

        [JsonPropertyName("byte_count")]
        public int ByteCount { get; set; }
    }
}
