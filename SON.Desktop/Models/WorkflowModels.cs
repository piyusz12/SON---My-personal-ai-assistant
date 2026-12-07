// SON.Desktop/Models/WorkflowModels.cs — Typed DTOs for SON V4 Durable Workflow Engine IPC
//
// Architectural role in SON.Desktop:
//   - Represents durable multi-step workflows, individual tool steps, step-level approval gates,
//     checkpoint state, progress percentages, and sequential event streams for WorkflowViewModel.
using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace SON.Desktop.Models
{
    /// <summary>Persisted workflow header record and state-transition capability helpers.</summary>
    public class WorkflowRecordDto
    {
        [JsonPropertyName("workflow_id")]
        public string WorkflowId { get; set; } = string.Empty;

        [JsonPropertyName("objective")]
        public string Objective { get; set; } = string.Empty;

        [JsonPropertyName("state")]
        public string State { get; set; } = "Draft";

        [JsonPropertyName("correlation_id")]
        public string CorrelationId { get; set; } = string.Empty;

        [JsonPropertyName("user_id")]
        public string UserId { get; set; } = "usr_primary";

        [JsonPropertyName("session_id")]
        public string SessionId { get; set; } = string.Empty;

        [JsonPropertyName("planner_model")]
        public string? PlannerModel { get; set; }

        [JsonPropertyName("plan_version")]
        public string? PlanVersion { get; set; }

        [JsonPropertyName("summary")]
        public string? Summary { get; set; }

        [JsonPropertyName("error_message")]
        public string? ErrorMessage { get; set; }

        [JsonPropertyName("revision")]
        public int Revision { get; set; }

        [JsonPropertyName("boot_id")]
        public string BootId { get; set; } = string.Empty;

        [JsonPropertyName("created_at")]
        public string CreatedAt { get; set; } = string.Empty;

        [JsonPropertyName("updated_at")]
        public string UpdatedAt { get; set; } = string.Empty;

        [JsonPropertyName("started_at")]
        public string? StartedAt { get; set; }

        [JsonPropertyName("completed_at")]
        public string? CompletedAt { get; set; }

        public bool IsActive => State is "Planning" or "Ready" or "Running" or "AwaitingApproval" or "WaitingForUser";
        public bool IsTerminal => State is "Completed" or "Failed" or "Cancelled";
        public bool CanPause => State is "Running" or "Ready";
        public bool CanResume => State is "Paused" or "Ready";
        public bool CanCancel => !IsTerminal;
        public bool CanReplan => State is "Failed" or "Paused" or "RecoveryRequired";
    }

    /// <summary>Individual planned or executed step within a durable workflow.</summary>
    public class WorkflowStepDto
    {
        [JsonPropertyName("workflow_id")]
        public string WorkflowId { get; set; } = string.Empty;

        [JsonPropertyName("step_id")]
        public string StepId { get; set; } = string.Empty;

        [JsonPropertyName("seq_order")]
        public int SeqOrder { get; set; }

        [JsonPropertyName("title")]
        public string Title { get; set; } = string.Empty;

        [JsonPropertyName("description")]
        public string Description { get; set; } = string.Empty;

        [JsonPropertyName("tool_name")]
        public string ToolName { get; set; } = string.Empty;

        [JsonPropertyName("arguments")]
        public JsonElement Arguments { get; set; }

        [JsonPropertyName("args_hash")]
        public string ArgsHash { get; set; } = string.Empty;

        [JsonPropertyName("dependencies")]
        public List<string> Dependencies { get; set; } = new();

        [JsonPropertyName("expected_result")]
        public string ExpectedResult { get; set; } = string.Empty;

        [JsonPropertyName("risk_tier")]
        public string RiskTier { get; set; } = "LOW";

        [JsonPropertyName("requires_approval")]
        public bool RequiresApproval { get; set; }

        [JsonPropertyName("retry_eligible")]
        public bool RetryEligible { get; set; }

        [JsonPropertyName("idempotent")]
        public bool Idempotent { get; set; }

        [JsonPropertyName("max_retries")]
        public int MaxRetries { get; set; }

        [JsonPropertyName("retry_count")]
        public int RetryCount { get; set; }

        [JsonPropertyName("timeout_seconds")]
        public double TimeoutSeconds { get; set; }

        [JsonPropertyName("required")]
        public bool Required { get; set; } = true;

        [JsonPropertyName("status")]
        public string Status { get; set; } = "Pending";

        [JsonPropertyName("started_at")]
        public string? StartedAt { get; set; }

        [JsonPropertyName("completed_at")]
        public string? CompletedAt { get; set; }

        [JsonPropertyName("duration_ms")]
        public double? DurationMs { get; set; }

        [JsonPropertyName("output")]
        public JsonElement? Output { get; set; }

        [JsonPropertyName("error_message")]
        public string? ErrorMessage { get; set; }

        [JsonPropertyName("failure_kind")]
        public string? FailureKind { get; set; }

        [JsonPropertyName("verified")]
        public bool Verified { get; set; }

        public int DisplayOrder => SeqOrder + 1;
        public string DependenciesSummary => Dependencies.Count == 0
            ? "No prerequisites"
            : $"Depends on: {string.Join(", ", Dependencies)}";
        public string ArgumentsPreview => Arguments.ValueKind is JsonValueKind.Undefined or JsonValueKind.Null
            ? "{}"
            : JsonSerializer.Serialize(Arguments);
        public string OutputPreview => Output is { } o && o.ValueKind is not JsonValueKind.Undefined and not JsonValueKind.Null
            ? JsonSerializer.Serialize(o)
            : (ErrorMessage ?? "Pending output");
        public bool CanRetry => (Status == "Failed" || Status == "RecoveryRequired") && FailureKind != "security_denied";
        public string DurationText => DurationMs is { } d ? $"{d:F0} ms" : "-";
    }

    /// <summary>Pending or resolved approval request guarding a high-risk workflow step.</summary>
    public class WorkflowApprovalDto
    {
        [JsonPropertyName("approval_id")]
        public string ApprovalId { get; set; } = string.Empty;

        [JsonPropertyName("workflow_id")]
        public string WorkflowId { get; set; } = string.Empty;

        [JsonPropertyName("step_id")]
        public string StepId { get; set; } = string.Empty;

        [JsonPropertyName("tool_name")]
        public string ToolName { get; set; } = string.Empty;

        [JsonPropertyName("args_hash")]
        public string ArgsHash { get; set; } = string.Empty;

        [JsonPropertyName("user_id")]
        public string UserId { get; set; } = string.Empty;

        [JsonPropertyName("session_id")]
        public string SessionId { get; set; } = string.Empty;

        [JsonPropertyName("risk_tier")]
        public string RiskTier { get; set; } = "HIGH";

        [JsonPropertyName("status")]
        public string Status { get; set; } = "PENDING";

        [JsonPropertyName("requested_at")]
        public string RequestedAt { get; set; } = string.Empty;

        [JsonPropertyName("expires_at")]
        public double ExpiresAt { get; set; }

        [JsonPropertyName("resolved_at")]
        public string? ResolvedAt { get; set; }

        [JsonPropertyName("resolved_by")]
        public string? ResolvedBy { get; set; }

        [JsonPropertyName("reason")]
        public string? Reason { get; set; }

        [JsonIgnore]
        public string ActionTargetSummary { get; set; } = "Review exact target and arguments before approving.";

        public bool IsPending => Status == "PENDING";
    }

    /// <summary>Durable execution checkpoint persisted by the workflow engine for crash recovery.</summary>
    public class WorkflowCheckpointDto
    {
        [JsonPropertyName("checkpoint_id")]
        public string CheckpointId { get; set; } = string.Empty;

        [JsonPropertyName("workflow_id")]
        public string WorkflowId { get; set; } = string.Empty;

        [JsonPropertyName("last_event_seq")]
        public long LastEventSeq { get; set; }

        [JsonPropertyName("state")]
        public string State { get; set; } = string.Empty;

        [JsonPropertyName("completed_steps")]
        public List<string> CompletedSteps { get; set; } = new();

        [JsonPropertyName("in_flight_steps")]
        public List<string> InFlightSteps { get; set; } = new();

        [JsonPropertyName("created_at")]
        public string CreatedAt { get; set; } = string.Empty;
    }

    /// <summary>Step completion counts and overall percentage progress for a workflow.</summary>
    public class WorkflowProgressDto
    {
        [JsonPropertyName("total_steps")]
        public int TotalSteps { get; set; }

        [JsonPropertyName("completed_steps")]
        public int CompletedSteps { get; set; }

        [JsonPropertyName("failed_steps")]
        public int FailedSteps { get; set; }

        [JsonPropertyName("running_steps")]
        public int RunningSteps { get; set; }

        [JsonPropertyName("waiting_approval_steps")]
        public int WaitingApprovalSteps { get; set; }

        [JsonPropertyName("recovery_required_steps")]
        public int RecoveryRequiredSteps { get; set; }

        [JsonPropertyName("percent")]
        public double Percent { get; set; }

        public string DisplayProgressText => TotalSteps == 0
            ? "Unplanned"
            : $"{CompletedSteps}/{TotalSteps} verified ({Percent:F0}%)";
    }

    /// <summary>Sequential audit/timeline event emitted during workflow planning and execution.</summary>
    public class WorkflowEventDto
    {
        [JsonPropertyName("id")]
        public long Id { get; set; }

        [JsonPropertyName("workflow_id")]
        public string WorkflowId { get; set; } = string.Empty;

        [JsonPropertyName("seq")]
        public long Seq { get; set; }

        [JsonPropertyName("event_type")]
        public string EventType { get; set; } = string.Empty;

        [JsonPropertyName("step_id")]
        public string? StepId { get; set; }

        [JsonPropertyName("actor")]
        public string Actor { get; set; } = string.Empty;

        [JsonPropertyName("correlation_id")]
        public string CorrelationId { get; set; } = string.Empty;

        [JsonPropertyName("payload")]
        public JsonElement Payload { get; set; }

        [JsonPropertyName("created_at")]
        public string CreatedAt { get; set; } = string.Empty;

        public string DisplayLine
        {
            get
            {
                string stepTag = string.IsNullOrEmpty(StepId) ? "" : $" [{StepId}]";
                string sevTag = EventType.Contains("Fail", StringComparison.OrdinalIgnoreCase)
                    || EventType.Contains("Reject", StringComparison.OrdinalIgnoreCase)
                    ? "[FAILED]"
                    : EventType.Contains("Approval", StringComparison.OrdinalIgnoreCase)
                        || EventType.Contains("Recover", StringComparison.OrdinalIgnoreCase)
                        ? "[PENDING]"
                        : EventType.Contains("Completed", StringComparison.OrdinalIgnoreCase)
                            || EventType.Contains("Granted", StringComparison.OrdinalIgnoreCase)
                            ? "[SUCCESS]"
                            : "[INFO]";
                return $"{sevTag} #{Seq} {EventType}{stepTag} by {Actor}";
            }
        }
    }

    /// <summary>Full workflow inspection payload combining record, steps, approvals, checkpoint, and progress.</summary>
    public class WorkflowDetailDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("workflow")]
        public WorkflowRecordDto Workflow { get; set; } = new();

        [JsonPropertyName("steps")]
        public List<WorkflowStepDto> Steps { get; set; } = new();

        [JsonPropertyName("approvals")]
        public List<WorkflowApprovalDto> Approvals { get; set; } = new();

        [JsonPropertyName("latest_checkpoint")]
        public WorkflowCheckpointDto? LatestCheckpoint { get; set; }

        [JsonPropertyName("progress")]
        public WorkflowProgressDto Progress { get; set; } = new();

        [JsonIgnore]
        public string? ErrorMessage { get; set; }

        public List<WorkflowApprovalDto> PendingApprovals => Approvals.Where(a => a.IsPending).ToList();
    }

    /// <summary>Summary entry returned in <c>workflow.list</c> for the workflow sidebar list.</summary>
    public class WorkflowListItemDto
    {
        [JsonPropertyName("workflow")]
        public WorkflowRecordDto Workflow { get; set; } = new();

        [JsonPropertyName("progress")]
        public WorkflowProgressDto Progress { get; set; } = new();

        [JsonPropertyName("pending_approvals")]
        public int PendingApprovals { get; set; }
    }

    /// <summary>Top-level response envelope for <c>workflow.list</c>.</summary>
    public class WorkflowListResultDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("count")]
        public int Count { get; set; }

        [JsonPropertyName("workflows")]
        public List<WorkflowListItemDto> Workflows { get; set; } = new();
    }
}
