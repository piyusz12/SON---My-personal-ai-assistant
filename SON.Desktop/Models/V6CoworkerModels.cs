// SON.Desktop/Models/V6CoworkerModels.cs — Strongly-typed DTOs for SON V6.0 Goals,
// Projects, Milestones, Side Conversations, Artifact Verification & Monitoring Summary.
using System.Collections.Generic;
using System.Text.Json.Serialization;

namespace SON.Desktop.Models
{
    public class ProjectDto
    {
        [JsonPropertyName("project_id")]
        public string ProjectId { get; set; } = string.Empty;

        [JsonPropertyName("name")]
        public string Name { get; set; } = string.Empty;

        [JsonPropertyName("description")]
        public string Description { get; set; } = string.Empty;

        [JsonPropertyName("workspace_path")]
        public string? WorkspacePath { get; set; }

        [JsonPropertyName("status")]
        public string Status { get; set; } = "active";

        [JsonPropertyName("priority")]
        public long Priority { get; set; } = 2;

        [JsonPropertyName("tags")]
        public List<string> Tags { get; set; } = new();
    }

    public class MilestoneDto
    {
        [JsonPropertyName("milestone_id")]
        public string MilestoneId { get; set; } = string.Empty;

        [JsonPropertyName("goal_id")]
        public string GoalId { get; set; } = string.Empty;

        [JsonPropertyName("title")]
        public string Title { get; set; } = string.Empty;

        [JsonPropertyName("status")]
        public string Status { get; set; } = "pending";

        [JsonPropertyName("due_at")]
        public string? DueAt { get; set; }

        public bool IsCompleted => Status == "completed";
    }

    public class GoalDto
    {
        [JsonPropertyName("goal_id")]
        public string GoalId { get; set; } = string.Empty;

        [JsonPropertyName("project_id")]
        public string? ProjectId { get; set; }

        [JsonPropertyName("title")]
        public string Title { get; set; } = string.Empty;

        [JsonPropertyName("description")]
        public string Description { get; set; } = string.Empty;

        [JsonPropertyName("status")]
        public string Status { get; set; } = "active";

        [JsonPropertyName("target_date")]
        public string? TargetDate { get; set; }

        [JsonPropertyName("progress_percent")]
        public double ProgressPercent { get; set; }

        [JsonPropertyName("blocker_reason")]
        public string? BlockerReason { get; set; }

        [JsonPropertyName("next_action")]
        public string NextAction { get; set; } = string.Empty;

        [JsonPropertyName("milestones")]
        public List<MilestoneDto> Milestones { get; set; } = new();

        public string ProgressLabel => $"{ProgressPercent:F0}%";
    }

    public class GoalPlanStepDto
    {
        [JsonPropertyName("step_index")]
        public int StepIndex { get; set; }

        [JsonPropertyName("title")]
        public string Title { get; set; } = string.Empty;

        [JsonPropertyName("expected_outcome")]
        public string ExpectedOutcome { get; set; } = string.Empty;
    }

    public class GoalExecutionBlueprintDto
    {
        [JsonPropertyName("goal_id")]
        public string GoalId { get; set; } = string.Empty;

        [JsonPropertyName("goal_title")]
        public string GoalTitle { get; set; } = string.Empty;

        [JsonPropertyName("workflow_objective")]
        public string WorkflowObjective { get; set; } = string.Empty;

        [JsonPropertyName("steps")]
        public List<GoalPlanStepDto> Steps { get; set; } = new();
    }

    public class ArtifactVerificationDto
    {
        [JsonPropertyName("path")]
        public string Path { get; set; } = string.Empty;

        [JsonPropertyName("exists")]
        public bool Exists { get; set; }

        [JsonPropertyName("non_empty")]
        public bool NonEmpty { get; set; }

        [JsonPropertyName("byte_size")]
        public long ByteSize { get; set; }

        [JsonPropertyName("format")]
        public string Format { get; set; } = string.Empty;

        [JsonPropertyName("structurally_valid")]
        public bool StructurallyValid { get; set; }

        [JsonPropertyName("detail")]
        public string Detail { get; set; } = string.Empty;
    }

    public class ConversationRecordDto
    {
        [JsonPropertyName("conversation_id")]
        public string ConversationId { get; set; } = string.Empty;

        [JsonPropertyName("title")]
        public string Title { get; set; } = "New Conversation";

        [JsonPropertyName("project_id")]
        public string? ProjectId { get; set; }

        [JsonPropertyName("goal_id")]
        public string? GoalId { get; set; }
    }

    public class MonitoringSummaryDto
    {
        [JsonPropertyName("overdue_goals")]
        public List<GoalDto> OverdueGoals { get; set; } = new();

        [JsonPropertyName("overdue_milestones")]
        public List<MilestoneDto> OverdueMilestones { get; set; } = new();

        [JsonPropertyName("pending_approvals_count")]
        public int PendingApprovalsCount { get; set; }

        [JsonPropertyName("pending_approvals")]
        public List<ApprovalItem> PendingApprovals { get; set; } = new();

        [JsonPropertyName("unavailable_services")]
        public List<string> UnavailableServices { get; set; } = new();

        [JsonPropertyName("recent_routine_runs")]
        public List<RoutineRunDto> RecentRoutineRuns { get; set; } = new();
    }
}
