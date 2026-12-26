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

        [JsonPropertyName("objective")]
        public string Objective { get; set; } = string.Empty;

        [JsonPropertyName("deadline")]
        public string? Deadline { get; set; }

        [JsonPropertyName("autonomy_level")]
        public int AutonomyLevel { get; set; } = 1;

        [JsonPropertyName("approval_policy")]
        public string ApprovalPolicy { get; set; } = "ask_protected";

        [JsonPropertyName("profile_id")]
        public string? ProfileId { get; set; }

        public string AutonomyLabel => $"L{AutonomyLevel}";
    }

    public class ProjectTaskDto
    {
        [JsonPropertyName("task_id")] public string TaskId { get; set; } = string.Empty;
        [JsonPropertyName("project_id")] public string ProjectId { get; set; } = string.Empty;
        [JsonPropertyName("title")] public string Title { get; set; } = string.Empty;
        [JsonPropertyName("objective")] public string Objective { get; set; } = string.Empty;
        [JsonPropertyName("status")] public string Status { get; set; } = "pending";
        [JsonPropertyName("complexity")] public string Complexity { get; set; } = "medium";
        [JsonPropertyName("depends_on")] public List<string> DependsOn { get; set; } = new();
        [JsonPropertyName("tool_name")] public string? ToolName { get; set; }
        [JsonPropertyName("requires_approval")] public bool RequiresApproval { get; set; }
        [JsonPropertyName("idempotent")] public bool Idempotent { get; set; } = true;
        [JsonPropertyName("verification_criteria")] public string VerificationCriteria { get; set; } = string.Empty;
        [JsonPropertyName("result_summary")] public string ResultSummary { get; set; } = string.Empty;
        [JsonPropertyName("recovery_state")] public string? RecoveryState { get; set; }
        [JsonPropertyName("workflow_id")] public string? WorkflowId { get; set; }
        [JsonPropertyName("attempt_count")] public long AttemptCount { get; set; }
        public string DepsLabel => DependsOn.Count == 0 ? "root" : $"deps: {DependsOn.Count}";
        public string ToolSummaryLabel =>
            $"{(string.IsNullOrWhiteSpace(ToolName) ? "agent" : ToolName)} · {(RequiresApproval ? "approval-gated" : "permitted")} · {(Idempotent ? "idempotent" : "non-idempotent")} · attempts: {AttemptCount}";
        public bool IsAwaitingApproval => Status == "waiting_for_approval";
        public bool CanRetry => Status is "failed" or "blocked" or "cancelled";
        public bool HasResultSummary => !string.IsNullOrWhiteSpace(ResultSummary);
    }

    public class ProjectArtifactDto
    {
        [JsonPropertyName("artifact_id")] public string ArtifactId { get; set; } = string.Empty;
        [JsonPropertyName("project_id")] public string ProjectId { get; set; } = string.Empty;
        [JsonPropertyName("task_id")] public string? TaskId { get; set; }
        [JsonPropertyName("path")] public string Path { get; set; } = string.Empty;
        [JsonPropertyName("kind")] public string Kind { get; set; } = "file";
        [JsonPropertyName("byte_size")] public long ByteSize { get; set; }
        [JsonPropertyName("sha256")] public string? Sha256 { get; set; }
        [JsonPropertyName("structurally_valid")] public bool StructurallyValid { get; set; }
        [JsonPropertyName("verification_detail")] public string VerificationDetail { get; set; } = string.Empty;
        public string ValidityLabel => StructurallyValid ? $"VERIFIED ({ByteSize} B)" : "INVALID";
    }

    public class ProjectDecisionDto
    {
        [JsonPropertyName("decision_id")] public string DecisionId { get; set; } = string.Empty;
        [JsonPropertyName("title")] public string Title { get; set; } = string.Empty;
        [JsonPropertyName("rationale")] public string Rationale { get; set; } = string.Empty;
        [JsonPropertyName("decided_by")] public string DecidedBy { get; set; } = "user";
        [JsonPropertyName("created_at")] public string CreatedAt { get; set; } = string.Empty;
    }

    public class ProjectProgressEventDto
    {
        [JsonPropertyName("event_id")] public string EventId { get; set; } = string.Empty;
        [JsonPropertyName("event_type")] public string EventType { get; set; } = string.Empty;
        [JsonPropertyName("actor")] public string Actor { get; set; } = string.Empty;
        [JsonPropertyName("summary")] public string Summary { get; set; } = string.Empty;
        [JsonPropertyName("created_at")] public string CreatedAt { get; set; } = string.Empty;
    }

    public class ScopedMemoryDto
    {
        [JsonPropertyName("id")] public long Id { get; set; }
        [JsonPropertyName("fact")] public string Fact { get; set; } = string.Empty;
        [JsonPropertyName("memory_scope")] public string MemoryScope { get; set; } = "project_knowledge";
        [JsonPropertyName("category")] public string Category { get; set; } = "general";
        [JsonPropertyName("pinned")] public bool Pinned { get; set; }
    }

    public class ProjectDetailDto
    {
        [JsonPropertyName("project")] public ProjectDto Project { get; set; } = new();
        [JsonPropertyName("goals")] public List<GoalDto> Goals { get; set; } = new();
        [JsonPropertyName("tasks")] public List<ProjectTaskDto> Tasks { get; set; } = new();
        [JsonPropertyName("artifacts")] public List<ProjectArtifactDto> Artifacts { get; set; } = new();
        [JsonPropertyName("decisions")] public List<ProjectDecisionDto> Decisions { get; set; } = new();
        [JsonPropertyName("progress_history")] public List<ProjectProgressEventDto> ProgressHistory { get; set; } = new();
        [JsonPropertyName("memories")] public List<ScopedMemoryDto> Memories { get; set; } = new();
        [JsonPropertyName("completed_tasks")] public int CompletedTasks { get; set; }
        [JsonPropertyName("total_tasks")] public int TotalTasks { get; set; }
        [JsonPropertyName("task_progress_percent")] public double TaskProgressPercent { get; set; }
        public string TaskProgressLabel => TotalTasks == 0 ? "No tasks planned" : $"{CompletedTasks}/{TotalTasks} verified ({TaskProgressPercent:F0}%)";
    }

    public class ProjectPlanDraftDto
    {
        [JsonPropertyName("project_id")] public string ProjectId { get; set; } = string.Empty;
        [JsonPropertyName("objective")] public string Objective { get; set; } = string.Empty;
        [JsonPropertyName("missing_information")] public List<string> MissingInformation { get; set; } = new();
        [JsonPropertyName("approval_requirements")] public List<string> ApprovalRequirements { get; set; } = new();
        [JsonPropertyName("complexity_estimate")] public string ComplexityEstimate { get; set; } = "low";
        [JsonPropertyName("parallel_groups")] public List<List<string>> ParallelGroups { get; set; } = new();
    }

    public class ProactiveSettingsDto
    {
        [JsonPropertyName("enabled")] public bool Enabled { get; set; } = true;
        [JsonPropertyName("quiet_hours_enabled")] public bool QuietHoursEnabled { get; set; }
        [JsonPropertyName("quiet_start_hour")] public int QuietStartHour { get; set; } = 22;
        [JsonPropertyName("quiet_end_hour")] public int QuietEndHour { get; set; } = 7;
        [JsonPropertyName("max_items_per_digest")] public int MaxItemsPerDigest { get; set; } = 15;
        [JsonPropertyName("max_runs_per_day")] public int MaxRunsPerDay { get; set; } = 12;
        [JsonPropertyName("allow_overdue_reminders")] public bool AllowOverdueReminders { get; set; } = true;
        [JsonPropertyName("allow_blocked_alerts")] public bool AllowBlockedAlerts { get; set; } = true;
        [JsonPropertyName("allow_unfinished_summaries")] public bool AllowUnfinishedSummaries { get; set; } = true;
        [JsonPropertyName("watched_repos")] public List<string> WatchedRepos { get; set; } = new();
    }

    public class ProactiveDigestItemDto
    {
        [JsonPropertyName("kind")] public string Kind { get; set; } = string.Empty;
        [JsonPropertyName("project_id")] public string? ProjectId { get; set; }
        [JsonPropertyName("title")] public string Title { get; set; } = string.Empty;
        [JsonPropertyName("detail")] public string Detail { get; set; } = string.Empty;
    }

    public class ProactiveDigestDto
    {
        [JsonPropertyName("generated_at")] public string GeneratedAt { get; set; } = string.Empty;
        [JsonPropertyName("suppressed_by_quiet_hours")] public bool SuppressedByQuietHours { get; set; }
        [JsonPropertyName("disabled")] public bool Disabled { get; set; }
        [JsonPropertyName("items")] public List<ProactiveDigestItemDto> Items { get; set; } = new();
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

        [JsonPropertyName("summary")]
        public string Summary { get; set; } = string.Empty;

        [JsonPropertyName("pinned")]
        public bool Pinned { get; set; }

        [JsonPropertyName("archived")]
        public bool Archived { get; set; }

        [JsonPropertyName("created_at")]
        public string CreatedAt { get; set; } = string.Empty;

        [JsonPropertyName("updated_at")]
        public string UpdatedAt { get; set; } = string.Empty;
    }

    public class ConversationMessageRecordDto
    {
        [JsonPropertyName("id")]
        public long Id { get; set; }

        [JsonPropertyName("conversation_id")]
        public string ConversationId { get; set; } = string.Empty;

        [JsonPropertyName("role")]
        public string Role { get; set; } = string.Empty;

        [JsonPropertyName("content")]
        public string Content { get; set; } = string.Empty;

        [JsonPropertyName("created_at")]
        public string CreatedAt { get; set; } = string.Empty;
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
