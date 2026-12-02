using System;
using System.Collections.Generic;
using System.Text.Json.Serialization;

namespace SON.Desktop.Models
{
    public class ComponentHealthDto
    {
        [JsonPropertyName("component_id")]
        public string ComponentId { get; set; } = string.Empty;

        [JsonPropertyName("display_name")]
        public string DisplayName { get; set; } = string.Empty;

        [JsonPropertyName("state")]
        public string State { get; set; } = "unknown";

        [JsonPropertyName("liveness")]
        public bool Liveness { get; set; }

        [JsonPropertyName("readiness")]
        public bool Readiness { get; set; }

        [JsonPropertyName("capabilities")]
        public List<string> Capabilities { get; set; } = new();

        [JsonPropertyName("last_success_epoch")]
        public double LastSuccessEpoch { get; set; }

        [JsonPropertyName("latest_failure")]
        public string? LatestFailure { get; set; }

        [JsonPropertyName("error_class")]
        public string ErrorClass { get; set; } = "none";

        [JsonPropertyName("recovery_state")]
        public string RecoveryState { get; set; } = "idle";

        [JsonPropertyName("restart_count")]
        public int RestartCount { get; set; }

        [JsonPropertyName("consecutive_failures")]
        public int ConsecutiveFailures { get; set; }

        [JsonPropertyName("latency_ms")]
        public double LatencyMs { get; set; }

        [JsonPropertyName("details")]
        public string Details { get; set; } = string.Empty;

        [JsonPropertyName("requires_user_action")]
        public bool RequiresUserAction { get; set; }

        [JsonPropertyName("suggested_user_action")]
        public string? SuggestedUserAction { get; set; }

        public string LivenessReadinessText => $"Live={(Liveness ? "Yes" : "No")} | Ready={(Readiness ? "Yes" : "No")}";
        public string CapabilitiesDisplay => Capabilities.Count > 0 ? string.Join(", ", Capabilities) : "—";
        public string LastSuccessDisplay => LastSuccessEpoch > 0
            ? DateTimeOffset.FromUnixTimeSeconds((long)LastSuccessEpoch).ToLocalTime().ToString("HH:mm:ss")
            : "—";
        public string LatestFailureDisplay => string.IsNullOrWhiteSpace(LatestFailure) ? "None" : LatestFailure!;
    }

    public class HealthSnapshotInnerDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = "unknown";

        [JsonPropertyName("version")]
        public string Version { get; set; } = string.Empty;

        [JsonPropertyName("components")]
        public Dictionary<string, ComponentHealthDto> Components { get; set; } = new();
    }

    public class CircuitBreakerDto
    {
        [JsonPropertyName("component")]
        public string Component { get; set; } = string.Empty;

        [JsonPropertyName("state")]
        public string State { get; set; } = "closed";

        [JsonPropertyName("consecutive_failures")]
        public int ConsecutiveFailures { get; set; }

        [JsonPropertyName("total_failures")]
        public long TotalFailures { get; set; }

        [JsonPropertyName("opened_count")]
        public long OpenedCount { get; set; }

        [JsonPropertyName("last_error")]
        public string? LastError { get; set; }

        [JsonPropertyName("last_error_class")]
        public string LastErrorClass { get; set; } = "none";
    }

    public class SupervisedTaskDto
    {
        [JsonPropertyName("task_id")]
        public string TaskId { get; set; } = string.Empty;

        [JsonPropertyName("task_type")]
        public string TaskType { get; set; } = string.Empty;

        [JsonPropertyName("state")]
        public string State { get; set; } = "unknown";

        [JsonPropertyName("restart_count")]
        public int RestartCount { get; set; }

        [JsonPropertyName("last_failure")]
        public string? LastFailure { get; set; }

        [JsonPropertyName("manual_restart_required")]
        public bool ManualRestartRequired { get; set; }
    }

    public class DiagnosticRecordDto
    {
        [JsonPropertyName("seq")]
        public long Seq { get; set; }

        [JsonPropertyName("timestamp_epoch")]
        public double TimestampEpoch { get; set; }

        [JsonPropertyName("severity")]
        public string Severity { get; set; } = "info";

        [JsonPropertyName("category")]
        public string Category { get; set; } = "operation";

        [JsonPropertyName("component")]
        public string Component { get; set; } = string.Empty;

        [JsonPropertyName("correlation_id")]
        public string? CorrelationId { get; set; }

        [JsonPropertyName("operation")]
        public string Operation { get; set; } = string.Empty;

        [JsonPropertyName("duration_ms")]
        public double DurationMs { get; set; }

        [JsonPropertyName("result")]
        public string Result { get; set; } = string.Empty;

        [JsonPropertyName("error_class")]
        public string ErrorClass { get; set; } = "none";

        [JsonPropertyName("message")]
        public string Message { get; set; } = string.Empty;

        public string TimeText => TimestampEpoch > 0
            ? DateTimeOffset.FromUnixTimeSeconds((long)TimestampEpoch).ToLocalTime().ToString("HH:mm:ss")
            : "--:--:--";
    }

    public class DiagnosticsSnapshotDto
    {
        [JsonPropertyName("total_recorded")]
        public long TotalRecorded { get; set; }

        [JsonPropertyName("errors_total")]
        public long ErrorsTotal { get; set; }

        [JsonPropertyName("slow_operations_total")]
        public long SlowOperationsTotal { get; set; }

        [JsonPropertyName("recovery_events_total")]
        public long RecoveryEventsTotal { get; set; }

        [JsonPropertyName("sink_healthy")]
        public bool SinkHealthy { get; set; } = true;

        [JsonPropertyName("records")]
        public List<DiagnosticRecordDto> Records { get; set; } = new();
    }

    public class ResourceSampleDto
    {
        [JsonPropertyName("cpu_percent")]
        public double CpuPercent { get; set; }

        [JsonPropertyName("ram_used_bytes")]
        public long RamUsedBytes { get; set; }

        [JsonPropertyName("ram_total_bytes")]
        public long RamTotalBytes { get; set; }

        [JsonPropertyName("vram_used_mb")]
        public long VramUsedMb { get; set; }

        [JsonPropertyName("vram_total_mb")]
        public long VramTotalMb { get; set; }

        [JsonPropertyName("process_rss_bytes")]
        public long ProcessRssBytes { get; set; }

        [JsonPropertyName("active_model_residency")]
        public int ActiveModelResidency { get; set; }
    }

    public class SystemHealthResponseDto
    {
        [JsonPropertyName("overall_status")]
        public string OverallStatus { get; set; } = "unknown";

        [JsonPropertyName("health_snapshot")]
        public HealthSnapshotInnerDto HealthSnapshot { get; set; } = new();

        [JsonPropertyName("limits")]
        public RuntimeLimitsDto Limits { get; set; } = new();

        [JsonPropertyName("resource_sample")]
        public ResourceSampleDto ResourceSample { get; set; } = new();

        [JsonPropertyName("circuit_breakers")]
        public List<CircuitBreakerDto> CircuitBreakers { get; set; } = new();

        [JsonPropertyName("supervised_tasks")]
        public List<SupervisedTaskDto> SupervisedTasks { get; set; } = new();

        [JsonPropertyName("active_workflows")]
        public int ActiveWorkflows { get; set; }

        [JsonPropertyName("active_browser_sessions")]
        public int ActiveBrowserSessions { get; set; }

        [JsonPropertyName("ipc_connections")]
        public int IpcConnections { get; set; }
    }

    public class BundleFileChecksumDto
    {
        [JsonPropertyName("file")]
        public string File { get; set; } = string.Empty;

        [JsonPropertyName("bytes")]
        public int Bytes { get; set; }

        [JsonPropertyName("sha256")]
        public string Sha256 { get; set; } = string.Empty;
    }

    public class DiagnosticBundlePreviewDto
    {
        [JsonPropertyName("requires_user_inspection")]
        public bool RequiresUserInspection { get; set; }

        [JsonPropertyName("excluded_sensitive_categories")]
        public List<string> ExcludedSensitiveCategories { get; set; } = new();

        [JsonPropertyName("entries")]
        public List<BundleFileChecksumDto> Entries { get; set; } = new();

        [JsonPropertyName("total_uncompressed_bytes")]
        public int TotalUncompressedBytes { get; set; }

        [JsonPropertyName("redacted_error_count")]
        public long RedactedErrorCount { get; set; }

        [JsonPropertyName("warning_note")]
        public string WarningNote { get; set; } = string.Empty;
    }
}
