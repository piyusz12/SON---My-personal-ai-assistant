// SON.Desktop/Models/ComputerUseModels.cs — Typed DTOs for SON V4.1 Browser & Multi-App Computer Use IPC
using System.Collections.Generic;
using System.Text.Json.Serialization;

namespace SON.Desktop.Models
{
    public class InstalledBrowserDto
    {
        [JsonPropertyName("kind")]
        public string Kind { get; set; } = string.Empty;

        [JsonPropertyName("display_name")]
        public string DisplayName { get; set; } = string.Empty;

        [JsonPropertyName("executable_path")]
        public string ExecutablePath { get; set; } = string.Empty;
    }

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

        public string SafetySummary => CaptchaOrMfaDetected != null
            ? $"HUMAN GATE ({CaptchaOrMfaDetected}) · AX nodes: {AxNodeCount}"
            : PromptInjectionDetected
                ? $"UNTRUSTED WEB CONTENT GUARDED · AX nodes: {AxNodeCount}"
                : $"Isolated DOM Observation · AX nodes: {AxNodeCount}";
    }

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

    public class AppCapabilityDto
    {
        [JsonPropertyName("app_id")]
        public string AppId { get; set; } = string.Empty;

        [JsonPropertyName("display_name")]
        public string DisplayName { get; set; } = string.Empty;

        [JsonPropertyName("installed")]
        public bool Installed { get; set; }

        [JsonPropertyName("recommended_adapter")]
        public string RecommendedAdapter { get; set; } = string.Empty;
    }

    public class WindowUiElementDto
    {
        [JsonPropertyName("name")]
        public string Name { get; set; } = string.Empty;

        [JsonPropertyName("control_type")]
        public string ControlType { get; set; } = string.Empty;

        [JsonPropertyName("automation_id")]
        public string AutomationId { get; set; } = string.Empty;
    }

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
