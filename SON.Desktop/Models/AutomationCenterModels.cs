// SON.Desktop/Models/AutomationCenterModels.cs — Typed DTOs for SON V4.2 Persistent Automation Center
//
// Architectural role in SON.Desktop:
//   - Maps Rust backend JSON payloads (`routine.*`, `automation.*`) onto strongly-typed C# DTOs.
//   - Exposes UI-friendly computed properties (TriggerSummary, ObjectivePreview, PolicySummary, DisplayLine)
//     bound directly by AutomationView and NotificationCenterService.
using System;
using System.Collections.Generic;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace SON.Desktop.Models
{
    /// <summary>
    /// Persistent scheduled or event-driven background routine definition returned by <c>routine.list</c>.
    /// </summary>
    public class BackgroundRoutineDto
    {
        [JsonPropertyName("routine_id")]
        public string RoutineId { get; set; } = string.Empty;

        [JsonPropertyName("name")]
        public string Name { get; set; } = string.Empty;

        [JsonPropertyName("description")]
        public string Description { get; set; } = string.Empty;

        [JsonPropertyName("enabled")]
        public bool Enabled { get; set; } = true;

        [JsonPropertyName("state")]
        public string State { get; set; } = "WaitingForTrigger";

        [JsonPropertyName("version")]
        public long Version { get; set; } = 1;

        [JsonPropertyName("user_id")]
        public string UserId { get; set; } = "usr_primary";

        [JsonPropertyName("trigger")]
        public JsonElement Trigger { get; set; }

        [JsonPropertyName("workflow_template")]
        public JsonElement WorkflowTemplate { get; set; }

        [JsonPropertyName("allowed_tools")]
        public List<string> AllowedTools { get; set; } = new();

        [JsonPropertyName("allowed_roots")]
        public List<string> AllowedRoots { get; set; } = new();

        [JsonPropertyName("autonomy_profile")]
        public string AutonomyProfile { get; set; } = "assisted";

        [JsonPropertyName("approval_policy")]
        public string ApprovalPolicy { get; set; } = "always_ask_protected";

        [JsonPropertyName("timezone")]
        public string Timezone { get; set; } = "Local";

        [JsonPropertyName("resolved_iana_timezone")]
        public string ResolvedIanaTimezone { get; set; } = "UTC";

        [JsonPropertyName("dst_behavior_note")]
        public string DstBehaviorNote { get; set; } = string.Empty;

        [JsonPropertyName("missed_run_policy")]
        public JsonElement MissedRunPolicy { get; set; }

        [JsonPropertyName("overlap_policy")]
        public JsonElement OverlapPolicy { get; set; }

        [JsonPropertyName("consecutive_failures")]
        public int ConsecutiveFailures { get; set; }

        [JsonPropertyName("total_runs")]
        public ulong TotalRuns { get; set; }

        [JsonPropertyName("notify_on_start")]
        public bool NotifyOnStart { get; set; }

        [JsonPropertyName("created_at")]
        public string CreatedAt { get; set; } = string.Empty;

        [JsonPropertyName("updated_at")]
        public string UpdatedAt { get; set; } = string.Empty;

        [JsonPropertyName("last_run_at")]
        public string? LastRunAt { get; set; }

        [JsonPropertyName("next_run_at")]
        public string? NextRunAt { get; set; }

        /// <summary>Human-readable summary of the trigger configuration (calendar, interval, folder watch, etc.).</summary>
        public string TriggerSummary
        {
            get
            {
                if (Trigger.ValueKind != JsonValueKind.Object) return "Manual";
                string kind = Trigger.TryGetProperty("type", out var t) ? (t.GetString() ?? "manual") : "manual";
                return kind switch
                {
                    "calendar" => $"Calendar ({Timezone})",
                    "interval" => $"Interval ({(Trigger.TryGetProperty("every_minutes", out var m) ? m.GetInt32() : 60)}m)",
                    "one_time" => "One-Time Schedule",
                    "filesystem" => $"Folder Watch ({(Trigger.TryGetProperty("root_dir", out var r) ? r.GetString() : "")})",
                    "process" => "Process Monitor",
                    "internal_event" => "Internal SON Event",
                    "condition" => "Condition Rule",
                    _ => "Manual / On-Demand"
                };
            }
        }

        public string ObjectivePreview
        {
            get
            {
                if (WorkflowTemplate.ValueKind == JsonValueKind.Object &&
                    WorkflowTemplate.TryGetProperty("objective_template", out var obj))
                {
                    return obj.GetString() ?? string.Empty;
                }
                return Description;
            }
        }

        public string PolicySummary =>
            $"v{Version} · {AutonomyProfile} · Approval={ApprovalPolicy} · Tools={AllowedTools.Count}";

        public string NextRunDisplay => string.IsNullOrWhiteSpace(NextRunAt) ? "On Event / Manual" : NextRunAt!;
        public string LastRunDisplay => string.IsNullOrWhiteSpace(LastRunAt) ? "Never" : LastRunAt!;
    }

    /// <summary>
    /// Execution record for a single triggered run of a <see cref="BackgroundRoutineDto"/>.
    /// </summary>
    public class RoutineRunDto
    {
        [JsonPropertyName("run_id")]
        public string RunId { get; set; } = string.Empty;

        [JsonPropertyName("routine_id")]
        public string RoutineId { get; set; } = string.Empty;

        [JsonPropertyName("routine_version")]
        public long RoutineVersion { get; set; }

        [JsonPropertyName("trigger_event_id")]
        public string TriggerEventId { get; set; } = string.Empty;

        [JsonPropertyName("trigger_source")]
        public string TriggerSource { get; set; } = string.Empty;

        [JsonPropertyName("trigger_timestamp")]
        public string TriggerTimestamp { get; set; } = string.Empty;

        [JsonPropertyName("scheduled_timestamp")]
        public string? ScheduledTimestamp { get; set; }

        [JsonPropertyName("started_at")]
        public string? StartedAt { get; set; }

        [JsonPropertyName("completed_at")]
        public string? CompletedAt { get; set; }

        [JsonPropertyName("workflow_id")]
        public string? WorkflowId { get; set; }

        [JsonPropertyName("state")]
        public string State { get; set; } = string.Empty;

        [JsonPropertyName("result_summary")]
        public string? ResultSummary { get; set; }

        [JsonPropertyName("approval_state")]
        public string? ApprovalState { get; set; }

        [JsonPropertyName("approval_id")]
        public string? ApprovalId { get; set; }

        [JsonPropertyName("failure_info")]
        public string? FailureInfo { get; set; }

        [JsonPropertyName("retry_count")]
        public int RetryCount { get; set; }

        public bool IsAwaitingApproval => State == "AwaitingApproval" && !string.IsNullOrWhiteSpace(ApprovalId);

        public string DisplayLine =>
            $"[{State}] {TriggerSource} · v{RoutineVersion} · {(WorkflowId ?? "pending")} — {ResultSummary ?? FailureInfo ?? TriggerTimestamp}";
    }

    /// <summary>
    /// Append-only audit event emitted during a routine run's lifecycle.
    /// </summary>
    public class RoutineEventDto
    {
        [JsonPropertyName("id")]
        public long Id { get; set; }

        [JsonPropertyName("run_id")]
        public string RunId { get; set; } = string.Empty;

        [JsonPropertyName("routine_id")]
        public string RoutineId { get; set; } = string.Empty;

        [JsonPropertyName("seq")]
        public long Seq { get; set; }

        [JsonPropertyName("event_type")]
        public string EventType { get; set; } = string.Empty;

        [JsonPropertyName("actor")]
        public string Actor { get; set; } = string.Empty;

        [JsonPropertyName("correlation_id")]
        public string CorrelationId { get; set; } = string.Empty;

        [JsonPropertyName("created_at")]
        public string CreatedAt { get; set; } = string.Empty;

        public string DisplayLine => $"#{Seq} {EventType} by {Actor} ({RunId})";
    }

    /// <summary>
    /// Health probe status for an individual trigger source (timer, file watcher, process monitor).
    /// </summary>
    public class EventSourceHealthDto
    {
        [JsonPropertyName("source_id")]
        public string SourceId { get; set; } = string.Empty;

        [JsonPropertyName("routine_id")]
        public string? RoutineId { get; set; }

        [JsonPropertyName("source_kind")]
        public string SourceKind { get; set; } = string.Empty;

        [JsonPropertyName("healthy")]
        public bool Healthy { get; set; }

        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("detail")]
        public string Detail { get; set; } = string.Empty;

        public string DisplayLine => $"[{(Healthy ? "HEALTHY" : "DEGRADED")}] {SourceKind}: {Status} — {Detail}";
    }

    /// <summary>
    /// User-configurable notification filtering and quiet-hours preferences synced to the backend.
    /// </summary>
    public class NotificationPreferencesDto
    {
        [JsonPropertyName("notify_approvals")]
        public bool NotifyApprovals { get; set; } = true;

        [JsonPropertyName("notify_failures")]
        public bool NotifyFailures { get; set; } = true;

        [JsonPropertyName("notify_completions")]
        public bool NotifyCompletions { get; set; } = false;

        [JsonPropertyName("quiet_hours_enabled")]
        public bool QuietHoursEnabled { get; set; } = false;

        [JsonPropertyName("quiet_start_hour")]
        public int QuietStartHour { get; set; } = 22;

        [JsonPropertyName("quiet_end_hour")]
        public int QuietEndHour { get; set; } = 7;

        [JsonPropertyName("hide_sensitive_content_on_lock_screen")]
        public bool HideSensitiveContentOnLockScreen { get; set; } = true;
    }

    /// <summary>
    /// Backend-generated routine alert surfaced into the desktop notification drawer.
    /// </summary>
    public class RoutineNotificationDto
    {
        [JsonPropertyName("notification_id")]
        public string NotificationId { get; set; } = string.Empty;

        [JsonPropertyName("routine_id")]
        public string? RoutineId { get; set; }

        [JsonPropertyName("run_id")]
        public string? RunId { get; set; }

        [JsonPropertyName("category")]
        public string Category { get; set; } = string.Empty;

        [JsonPropertyName("title")]
        public string Title { get; set; } = string.Empty;

        [JsonPropertyName("message")]
        public string Message { get; set; } = string.Empty;

        [JsonPropertyName("severity")]
        public string Severity { get; set; } = "info";

        [JsonPropertyName("created_at")]
        public string CreatedAt { get; set; } = string.Empty;

        public string DisplayLine => $"[{Severity.ToUpperInvariant()}] {Title}: {Message}";
    }

    /// <summary>
    /// Aggregate state of the background automation engine, scheduler queue, and trigger source health.
    /// </summary>
    public class AutomationEngineStatusDto
    {
        [JsonPropertyName("scheduler_state")]
        public string SchedulerState { get; set; } = "Active";

        [JsonPropertyName("global_paused")]
        public bool GlobalPaused { get; set; }

        [JsonPropertyName("total_routines")]
        public int TotalRoutines { get; set; }

        [JsonPropertyName("enabled_routines")]
        public int EnabledRoutines { get; set; }

        [JsonPropertyName("disabled_routines")]
        public int DisabledRoutines { get; set; }

        [JsonPropertyName("active_runs")]
        public int ActiveRuns { get; set; }

        [JsonPropertyName("waiting_approvals")]
        public int WaitingApprovals { get; set; }

        [JsonPropertyName("failed_runs")]
        public int FailedRuns { get; set; }

        [JsonPropertyName("queued_triggers")]
        public int QueuedTriggers { get; set; }

        [JsonPropertyName("dropped_or_coalesced_events")]
        public ulong DroppedOrCoalescedEvents { get; set; }

        [JsonPropertyName("dedup_suppressed_count")]
        public ulong DedupSuppressedCount { get; set; }

        [JsonPropertyName("recovery_required_count")]
        public int RecoveryRequiredCount { get; set; }

        [JsonPropertyName("last_successful_execution")]
        public string? LastSuccessfulExecution { get; set; }

        [JsonPropertyName("host_timezone")]
        public string HostTimezone { get; set; } = "Local";

        [JsonPropertyName("startup_recovery_done")]
        public bool StartupRecoveryDone { get; set; }

        [JsonPropertyName("source_health")]
        public List<EventSourceHealthDto> SourceHealth { get; set; } = new();
    }

    /// <summary>
    /// Top-level response payload for <c>automation.get_status</c>.
    /// </summary>
    public class AutomationStatusResponseDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("automation_status")]
        public AutomationEngineStatusDto AutomationStatus { get; set; } = new();

        [JsonPropertyName("notification_preferences")]
        public NotificationPreferencesDto NotificationPreferences { get; set; } = new();

        [JsonPropertyName("notifications")]
        public List<RoutineNotificationDto> Notifications { get; set; } = new();
    }
}
