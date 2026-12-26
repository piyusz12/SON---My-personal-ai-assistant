// SON.Desktop/Models/LiveComputerModels.cs — DTOs for SON V7.0 Live Computer Intelligence (`live.*` IPC).

using System.Collections.Generic;
using System.Text.Json.Serialization;

namespace SON.Desktop.Models
{
    public sealed class WindowBoundsDto
    {
        [JsonPropertyName("left")] public int Left { get; set; }
        [JsonPropertyName("top")] public int Top { get; set; }
        [JsonPropertyName("right")] public int Right { get; set; }
        [JsonPropertyName("bottom")] public int Bottom { get; set; }

        [JsonIgnore] public int Width => System.Math.Max(0, Right - Left);
        [JsonIgnore] public int Height => System.Math.Max(0, Bottom - Top);
    }

    public sealed class MonitorDescriptorDto
    {
        [JsonPropertyName("index")] public int Index { get; set; }
        [JsonPropertyName("device_name")] public string DeviceName { get; set; } = string.Empty;
        [JsonPropertyName("is_primary")] public bool IsPrimary { get; set; }
        [JsonPropertyName("bounds")] public WindowBoundsDto Bounds { get; set; } = new();
        [JsonPropertyName("work_area")] public WindowBoundsDto WorkArea { get; set; } = new();

        [JsonIgnore]
        public string DisplayLabel =>
            $"{DeviceName} ({Bounds.Width}x{Bounds.Height}){(IsPrimary ? " · Primary" : string.Empty)}";
    }

    public sealed class LiveCaptureTargetDto
    {
        [JsonPropertyName("mode")] public string Mode { get; set; } = "active_window";
        [JsonPropertyName("device_name")]
        [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
        public string? DeviceName { get; set; }
        [JsonPropertyName("hwnd")]
        [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
        public long? Hwnd { get; set; }
    }

    public sealed class LiveCaptureSettingsDto
    {
        [JsonPropertyName("capture_enabled")] public bool CaptureEnabled { get; set; }
        [JsonPropertyName("target")] public LiveCaptureTargetDto Target { get; set; } = new();
        [JsonPropertyName("capture_interval_ms")] public ulong CaptureIntervalMs { get; set; } = 1000;
        [JsonPropertyName("max_width")] public uint MaxWidth { get; set; } = 1280;
        [JsonPropertyName("jpeg_quality")] public byte JpegQuality { get; set; } = 72;
        [JsonPropertyName("min_frame_delta")] public double MinFrameDelta { get; set; } = 2.0;
        [JsonPropertyName("low_resource_mode")] public bool LowResourceMode { get; set; }
        [JsonPropertyName("include_ocr")] public bool IncludeOcr { get; set; } = true;
        [JsonPropertyName("include_uia")] public bool IncludeUia { get; set; } = true;
        [JsonPropertyName("include_browser_dom")] public bool IncludeBrowserDom { get; set; } = true;
        [JsonPropertyName("include_vision_model")] public bool IncludeVisionModel { get; set; }
        [JsonPropertyName("excluded_windows")] public List<string> ExcludedWindows { get; set; } = new();
        [JsonPropertyName("allow_apps")] public List<string> AllowApps { get; set; } = new();
        [JsonPropertyName("deny_apps")] public List<string> DenyApps { get; set; } = new();
        [JsonPropertyName("overlay_enabled")] public bool OverlayEnabled { get; set; }
        [JsonPropertyName("overlay_opacity")] public double OverlayOpacity { get; set; } = 0.85;
        [JsonPropertyName("coordinate_freshness_ms")] public ulong CoordinateFreshnessMs { get; set; } = 2500;
    }

    public sealed class LiveAudioSettingsDto
    {
        [JsonPropertyName("listening_enabled")] public bool ListeningEnabled { get; set; }
        [JsonPropertyName("echo_suppression_enabled")] public bool EchoSuppressionEnabled { get; set; } = true;
        [JsonPropertyName("tts_feedback_enabled")] public bool TtsFeedbackEnabled { get; set; }
        [JsonPropertyName("language")] public string Language { get; set; } = "auto";
        [JsonPropertyName("microphone_device")] public string? MicrophoneDevice { get; set; }
        [JsonPropertyName("mic_muted")] public bool MicMuted { get; set; }
        [JsonPropertyName("continuous_chunks_enabled")] public bool ContinuousChunksEnabled { get; set; }
    }

    public sealed class WindowSnapshotMetaDto
    {
        [JsonPropertyName("hwnd")] public long Hwnd { get; set; }
        [JsonPropertyName("title")] public string Title { get; set; } = string.Empty;
        [JsonPropertyName("process_name")] public string ProcessName { get; set; } = string.Empty;
        [JsonPropertyName("class_name")] public string ClassName { get; set; } = string.Empty;
        [JsonPropertyName("bounds")] public WindowBoundsDto Bounds { get; set; } = new();
    }

    public sealed class DesktopObservationDto
    {
        [JsonPropertyName("frame_seq")] public ulong FrameSeq { get; set; }
        [JsonPropertyName("timestamp_epoch_ms")] public ulong TimestampEpochMs { get; set; }
        [JsonPropertyName("sources")] public List<string> Sources { get; set; } = new();
        [JsonPropertyName("window")] public WindowSnapshotMetaDto? Window { get; set; }
        [JsonPropertyName("change_kind")] public string ChangeKind { get; set; } = "none";
        [JsonPropertyName("mean_abs_diff")] public double MeanAbsDiff { get; set; }
        [JsonPropertyName("meaningful_change")] public bool MeaningfulChange { get; set; }
        [JsonPropertyName("ui_summary")] public string UiSummary { get; set; } = string.Empty;
        [JsonPropertyName("ocr_text")] public string OcrText { get; set; } = string.Empty;
        [JsonPropertyName("browser_summary")] public string BrowserSummary { get; set; } = string.Empty;
        [JsonPropertyName("vision_summary")] public string VisionSummary { get; set; } = string.Empty;
        [JsonPropertyName("frame_width")] public uint FrameWidth { get; set; }
        [JsonPropertyName("frame_height")] public uint FrameHeight { get; set; }
        [JsonPropertyName("capture_ms")] public double CaptureMs { get; set; }
        [JsonPropertyName("perception_ms")] public double PerceptionMs { get; set; }
    }

    public sealed class LiveLatencyMetricsDto
    {
        [JsonPropertyName("capture_ms")] public double CaptureMs { get; set; }
        [JsonPropertyName("uia_ms")] public double UiaMs { get; set; }
        [JsonPropertyName("ocr_ms")] public double OcrMs { get; set; }
        [JsonPropertyName("browser_ms")] public double BrowserMs { get; set; }
        [JsonPropertyName("vision_ms")] public double VisionMs { get; set; }
        [JsonPropertyName("perception_total_ms")] public double PerceptionTotalMs { get; set; }
        [JsonPropertyName("planning_ms")] public double PlanningMs { get; set; }
        [JsonPropertyName("action_ms")] public double ActionMs { get; set; }
        [JsonPropertyName("verify_ms")] public double VerifyMs { get; set; }
        [JsonPropertyName("last_interrupt_ms")] public double LastInterruptMs { get; set; }
        [JsonPropertyName("frames_captured")] public ulong FramesCaptured { get; set; }
        [JsonPropertyName("frames_meaningful")] public ulong FramesMeaningful { get; set; }
        [JsonPropertyName("frames_skipped_unchanged")] public ulong FramesSkippedUnchanged { get; set; }
        [JsonPropertyName("frames_dropped_stale")] public ulong FramesDroppedStale { get; set; }
        [JsonPropertyName("effective_fps_cap")] public double EffectiveFpsCap { get; set; }
    }

    public sealed class LiveActionItemDto
    {
        [JsonPropertyName("action_id")] public string ActionId { get; set; } = string.Empty;
        [JsonPropertyName("timestamp_epoch_ms")] public ulong TimestampEpochMs { get; set; }
        [JsonPropertyName("label")] public string Label { get; set; } = string.Empty;
        [JsonPropertyName("route")] public string Route { get; set; } = string.Empty;
        [JsonPropertyName("risk_tier")] public string RiskTier { get; set; } = "low";
        [JsonPropertyName("status")] public string Status { get; set; } = string.Empty;
        [JsonPropertyName("detail")] public string Detail { get; set; } = string.Empty;
        [JsonPropertyName("verified")] public bool Verified { get; set; }
        [JsonPropertyName("target_bounds")] public WindowBoundsDto? TargetBounds { get; set; }
    }

    public sealed class OverlayHintDto
    {
        [JsonPropertyName("active")] public bool Active { get; set; }
        [JsonPropertyName("label")] public string Label { get; set; } = string.Empty;
        [JsonPropertyName("app_name")] public string AppName { get; set; } = string.Empty;
        [JsonPropertyName("step_text")] public string StepText { get; set; } = string.Empty;
        [JsonPropertyName("target_bounds")] public WindowBoundsDto? TargetBounds { get; set; }
        [JsonPropertyName("opacity")] public double Opacity { get; set; } = 0.85;
        [JsonPropertyName("updated_at_ms")] public ulong UpdatedAtMs { get; set; }
    }

    public sealed class PartialPreparationDto
    {
        [JsonPropertyName("utterance_id")] public string UtteranceId { get; set; } = string.Empty;
        [JsonPropertyName("partial_text")] public string PartialText { get; set; } = string.Empty;
        [JsonPropertyName("candidate_intent")] public string CandidateIntent { get; set; } = string.Empty;
        [JsonPropertyName("candidate_tools")] public List<string> CandidateTools { get; set; } = new();
        [JsonPropertyName("active_window_title")] public string? ActiveWindowTitle { get; set; }
        [JsonPropertyName("interruption_detected")] public string? InterruptionDetected { get; set; }
        [JsonPropertyName("consequential_executed")] public bool ConsequentialExecuted { get; set; }
    }

    public sealed class LiveSessionSnapshotDto
    {
        [JsonPropertyName("session_id")] public string? SessionId { get; set; }
        [JsonPropertyName("profile_id")] public string ProfileId { get; set; } = string.Empty;
        [JsonPropertyName("state")] public string State { get; set; } = "idle";
        [JsonPropertyName("kill_switch_engaged")] public bool KillSwitchEngaged { get; set; }
        [JsonPropertyName("capture_active")] public bool CaptureActive { get; set; }
        [JsonPropertyName("privacy_paused_reason")] public string? PrivacyPausedReason { get; set; }
        [JsonPropertyName("active_goal")] public string? ActiveGoal { get; set; }
        [JsonPropertyName("linked_workflow_id")] public string? LinkedWorkflowId { get; set; }
        [JsonPropertyName("capture_settings")] public LiveCaptureSettingsDto CaptureSettings { get; set; } = new();
        [JsonPropertyName("audio_settings")] public LiveAudioSettingsDto AudioSettings { get; set; } = new();
        [JsonPropertyName("last_observation")] public DesktopObservationDto? LastObservation { get; set; }
        [JsonPropertyName("last_partial")] public PartialPreparationDto? LastPartial { get; set; }
        [JsonPropertyName("injection_warnings")] public List<string> InjectionWarnings { get; set; } = new();
        [JsonPropertyName("pending_approval_ids")] public List<string> PendingApprovalIds { get; set; } = new();
        [JsonPropertyName("recent_actions")] public List<LiveActionItemDto> RecentActions { get; set; } = new();
        [JsonPropertyName("overlay_hint")] public OverlayHintDto? OverlayHint { get; set; }
        [JsonPropertyName("latency")] public LiveLatencyMetricsDto Latency { get; set; } = new();
        [JsonPropertyName("updated_at_ms")] public ulong UpdatedAtMs { get; set; }
    }

    public sealed class LiveSessionSummaryDto
    {
        [JsonPropertyName("session_id")] public string SessionId { get; set; } = string.Empty;
        [JsonPropertyName("profile_id")] public string ProfileId { get; set; } = string.Empty;
        [JsonPropertyName("state")] public string State { get; set; } = "idle";
        [JsonPropertyName("started_at_utc")] public string StartedAtUtc { get; set; } = string.Empty;
        [JsonPropertyName("updated_at_utc")] public string UpdatedAtUtc { get; set; } = string.Empty;
        [JsonPropertyName("active_goal")] public string? ActiveGoal { get; set; }
        [JsonPropertyName("pause_reason")] public string? PauseReason { get; set; }
        [JsonPropertyName("frames_captured")] public ulong FramesCaptured { get; set; }
        [JsonPropertyName("frames_meaningful")] public ulong FramesMeaningful { get; set; }
        [JsonPropertyName("actions_executed")] public ulong ActionsExecuted { get; set; }
    }

    public sealed class LivePreviewFrameDto
    {
        [JsonPropertyName("frame_seq")] public ulong FrameSeq { get; set; }
        [JsonPropertyName("captured_at_ms")] public ulong CapturedAtMs { get; set; }
        [JsonPropertyName("width")] public uint Width { get; set; }
        [JsonPropertyName("height")] public uint Height { get; set; }
        [JsonPropertyName("mime_type")] public string MimeType { get; set; } = "image/jpeg";
        [JsonPropertyName("data_base64")] public string DataBase64 { get; set; } = string.Empty;
    }

    public sealed class LiveKillResultDto
    {
        [JsonPropertyName("killed")] public bool Killed { get; set; }
        [JsonPropertyName("total_kill_ms")] public double TotalKillMs { get; set; }
        [JsonPropertyName("cancelled_turns")] public int CancelledTurns { get; set; }
        [JsonPropertyName("cancelled_workflows")] public int CancelledWorkflows { get; set; }
        [JsonPropertyName("browser_sessions_closed")] public int BrowserSessionsClosed { get; set; }
        [JsonPropertyName("snapshot")] public LiveSessionSnapshotDto? Snapshot { get; set; }
    }

    public sealed class LiveTaskResultDto
    {
        [JsonPropertyName("status")] public string Status { get; set; } = string.Empty;
        [JsonPropertyName("response")] public string Response { get; set; } = string.Empty;
        [JsonPropertyName("verified")] public bool Verified { get; set; }
        [JsonPropertyName("screen_changed")] public bool ScreenChanged { get; set; }
        [JsonPropertyName("snapshot")] public LiveSessionSnapshotDto? Snapshot { get; set; }
    }

    // SON V8.2 Project Skydive Multimodal Session DTOs
    public sealed class SchedulerSnapshotDto
    {
        [JsonPropertyName("active_model")] public string? ActiveModel { get; set; }
        [JsonPropertyName("active_workload")] public string? ActiveWorkload { get; set; }
        [JsonPropertyName("inference_status")] public string InferenceStatus { get; set; } = "idle";
        [JsonPropertyName("swap_count")] public ulong SwapCount { get; set; }
        [JsonPropertyName("embedding_evictions_prevented")] public ulong EmbeddingEvictionsPrevented { get; set; }
        [JsonPropertyName("vision_calls")] public ulong VisionCalls { get; set; }
        [JsonPropertyName("vision_skipped_unchanged")] public ulong VisionSkippedUnchanged { get; set; }
        [JsonPropertyName("reasoning_calls")] public ulong ReasoningCalls { get; set; }
        [JsonPropertyName("last_latency_ms")] public double LastLatencyMs { get; set; }
        [JsonPropertyName("queue_depth")] public int QueueDepth { get; set; }
        [JsonPropertyName("dropped_audio_chunks")] public ulong DroppedAudioChunks { get; set; }
        [JsonPropertyName("dropped_visual_frames")] public ulong DroppedVisualFrames { get; set; }
        [JsonPropertyName("vram_used_mib")] public ulong? VramUsedMib { get; set; }
        [JsonPropertyName("vram_total_mib")] public ulong? VramTotalMib { get; set; }
        [JsonPropertyName("gpu_util_pct")] public uint? GpuUtilPct { get; set; }
        [JsonPropertyName("gpu_temp_c")] public float? GpuTempC { get; set; }
        [JsonPropertyName("system_ram_used_mb")] public ulong? SystemRamUsedMb { get; set; }
        [JsonPropertyName("system_ram_total_mb")] public ulong? SystemRamTotalMb { get; set; }
        [JsonPropertyName("model_switching")] public bool ModelSwitching { get; set; }
        [JsonPropertyName("swap_reason")] public string? SwapReason { get; set; }
    }

    // SON V8.3 Live Workflow Plan, Approval & Verified Artifact DTOs
    public sealed class WorkflowStepSummaryDto
    {
        [JsonPropertyName("index")] public int Index { get; set; }
        [JsonPropertyName("label")] public string Label { get; set; } = string.Empty;
        [JsonPropertyName("tool_name")] public string ToolName { get; set; } = string.Empty;
        [JsonPropertyName("status")] public string Status { get; set; } = "pending";
        [JsonPropertyName("requires_approval")] public bool RequiresApproval { get; set; }
    }

    public sealed class PendingWorkflowPlanDto
    {
        [JsonPropertyName("plan_id")] public string PlanId { get; set; } = string.Empty;
        [JsonPropertyName("workflow_id")] public string WorkflowId { get; set; } = string.Empty;
        [JsonPropertyName("approval_id")] public string? ApprovalId { get; set; }
        [JsonPropertyName("workflow_kind")] public string WorkflowKind { get; set; } = "browser_markdown";
        [JsonPropertyName("goal")] public string Goal { get; set; } = string.Empty;
        [JsonPropertyName("source_kind")] public string SourceKind { get; set; } = string.Empty;
        [JsonPropertyName("source_label")] public string SourceLabel { get; set; } = string.Empty;
        [JsonPropertyName("proposed_path")] public string? ProposedPath { get; set; }
        [JsonPropertyName("filename")] public string? Filename { get; set; }
        [JsonPropertyName("content_preview")] public string ContentPreview { get; set; } = string.Empty;
        [JsonPropertyName("content_sha256")] public string? ContentSha256 { get; set; }
        [JsonPropertyName("requires_approval")] public bool RequiresApproval { get; set; }
        [JsonPropertyName("status")] public string Status { get; set; } = string.Empty;
        [JsonPropertyName("steps")] public List<WorkflowStepSummaryDto> Steps { get; set; } = new();
    }

    public sealed class VerifiedArtifactDto
    {
        [JsonPropertyName("path")] public string Path { get; set; } = string.Empty;
        [JsonPropertyName("bytes")] public int Bytes { get; set; }
        [JsonPropertyName("sha256")] public string Sha256 { get; set; } = string.Empty;
        [JsonPropertyName("verified")] public bool Verified { get; set; }
        [JsonPropertyName("verification_detail")] public string VerificationDetail { get; set; } = string.Empty;
        [JsonPropertyName("summary_preview")] public string SummaryPreview { get; set; } = string.Empty;
    }

    public sealed class LivePlanWorkflowResultDto
    {
        [JsonPropertyName("status")] public string Status { get; set; } = string.Empty;
        [JsonPropertyName("plan")] public PendingWorkflowPlanDto? Plan { get; set; }
        [JsonPropertyName("browser_url")] public string? BrowserUrl { get; set; }
        [JsonPropertyName("cdp_extract_ms")] public double CdpExtractMs { get; set; }
        [JsonPropertyName("extracted_chars")] public int ExtractedChars { get; set; }
        [JsonPropertyName("model_used")] public string? ModelUsed { get; set; }
        [JsonPropertyName("vision_triggered")] public bool VisionTriggered { get; set; }
        [JsonPropertyName("vision_reason")] public string? VisionReason { get; set; }
        [JsonPropertyName("prompt_injection_detected")] public bool PromptInjectionDetected { get; set; }
        [JsonPropertyName("planning_ms")] public double PlanningMs { get; set; }
        [JsonPropertyName("multimodal")] public MultimodalStatusDto? Multimodal { get; set; }
        [JsonPropertyName("snapshot")] public LiveSessionSnapshotDto? Snapshot { get; set; }
    }

    // SON V8.3.1 Policy-Gated Browser Navigation DTOs
    public sealed class BrowserSessionInfoDto
    {
        [JsonPropertyName("session_id")] public string SessionId { get; set; } = string.Empty;
        [JsonPropertyName("browser_kind")] public string BrowserKind { get; set; } = string.Empty;
        [JsonPropertyName("active_tab_id")] public string? ActiveTabId { get; set; }
        [JsonPropertyName("active_url")] public string? ActiveUrl { get; set; }
    }

    public sealed class BrowserNavigateResultDto
    {
        [JsonPropertyName("status")] public string Status { get; set; } = string.Empty;
        [JsonPropertyName("message")] public string? Message { get; set; }
        [JsonPropertyName("session_id")] public string SessionId { get; set; } = string.Empty;
        [JsonPropertyName("tab_id")] public string? TabId { get; set; }
        [JsonPropertyName("requested_url")] public string RequestedUrl { get; set; } = string.Empty;
        [JsonPropertyName("final_url")] public string FinalUrl { get; set; } = string.Empty;
        [JsonPropertyName("title")] public string Title { get; set; } = string.Empty;
        [JsonPropertyName("nav_ms")] public double NavMs { get; set; }
        [JsonPropertyName("prompt_injection_detected")] public bool PromptInjectionDetected { get; set; }
    }

    public sealed class LiveResolveApprovalResultDto
    {
        [JsonPropertyName("status")] public string Status { get; set; } = string.Empty;
        [JsonPropertyName("verified")] public bool Verified { get; set; }
        [JsonPropertyName("artifact")] public VerifiedArtifactDto? Artifact { get; set; }
        [JsonPropertyName("execution_ms")] public double ExecutionMs { get; set; }
        [JsonPropertyName("verify_ms")] public double VerifyMs { get; set; }
        [JsonPropertyName("multimodal")] public MultimodalStatusDto? Multimodal { get; set; }
        [JsonPropertyName("snapshot")] public LiveSessionSnapshotDto? Snapshot { get; set; }
    }

    public sealed class TranscriptEntryDto
    {
        [JsonPropertyName("timestamp_epoch_ms")] public ulong TimestampEpochMs { get; set; }
        [JsonPropertyName("source")] public string Source { get; set; } = "text";
        [JsonPropertyName("is_partial")] public bool IsPartial { get; set; }
        [JsonPropertyName("text")] public string Text { get; set; } = string.Empty;
    }

    public sealed class VisualObservationNoteDto
    {
        [JsonPropertyName("frame_seq")] public ulong FrameSeq { get; set; }
        [JsonPropertyName("timestamp_epoch_ms")] public ulong TimestampEpochMs { get; set; }
        [JsonPropertyName("app_name")] public string AppName { get; set; } = string.Empty;
        [JsonPropertyName("window_title")] public string WindowTitle { get; set; } = string.Empty;
        [JsonPropertyName("change_kind")] public string ChangeKind { get; set; } = "none";
        [JsonPropertyName("summary")] public string Summary { get; set; } = string.Empty;
    }

    public sealed class AssistantResponseEntryDto
    {
        [JsonPropertyName("timestamp_epoch_ms")] public ulong TimestampEpochMs { get; set; }
        [JsonPropertyName("model")] public string Model { get; set; } = string.Empty;
        [JsonPropertyName("text")] public string Text { get; set; } = string.Empty;
        [JsonPropertyName("spoke_tts")] public bool SpokeTts { get; set; }
        [JsonPropertyName("latency_ms")] public double LatencyMs { get; set; }
    }

    public sealed class MultimodalStatusDto
    {
        [JsonPropertyName("activity_state")] public string ActivityState { get; set; } = "idle";
        [JsonPropertyName("activity_label")] public string ActivityLabel { get; set; } = "Idle";
        [JsonPropertyName("mic_muted")] public bool MicMuted { get; set; }
        [JsonPropertyName("last_change_summary")] public string LastChangeSummary { get; set; } = string.Empty;
        [JsonPropertyName("recent_visual_observations")] public List<VisualObservationNoteDto> RecentVisualObservations { get; set; } = new();
        [JsonPropertyName("recent_transcripts")] public List<TranscriptEntryDto> RecentTranscripts { get; set; } = new();
        [JsonPropertyName("recent_responses")] public List<AssistantResponseEntryDto> RecentResponses { get; set; } = new();
        [JsonPropertyName("scheduler")] public SchedulerSnapshotDto Scheduler { get; set; } = new();
        [JsonPropertyName("pending_plan")] public PendingWorkflowPlanDto? PendingPlan { get; set; }
        [JsonPropertyName("last_artifact")] public VerifiedArtifactDto? LastArtifact { get; set; }
    }

    public sealed class MultimodalAskResultDto
    {
        [JsonPropertyName("status")] public string Status { get; set; } = string.Empty;
        [JsonPropertyName("response")] public string Response { get; set; } = string.Empty;
        [JsonPropertyName("model_used")] public string? ModelUsed { get; set; }
        [JsonPropertyName("vision_triggered")] public bool VisionTriggered { get; set; }
        [JsonPropertyName("vision_reason")] public string? VisionReason { get; set; }
        [JsonPropertyName("change_summary")] public string? ChangeSummary { get; set; }
        [JsonPropertyName("swapped_model")] public bool SwappedModel { get; set; }
        [JsonPropertyName("spoke_tts")] public bool SpokeTts { get; set; }
        [JsonPropertyName("tts_warning")] public string? TtsWarning { get; set; }
        [JsonPropertyName("latency_ms")] public double LatencyMs { get; set; }
        [JsonPropertyName("llm_ms")] public double LlmMs { get; set; }
        [JsonPropertyName("multimodal")] public MultimodalStatusDto? Multimodal { get; set; }
        [JsonPropertyName("snapshot")] public LiveSessionSnapshotDto? Snapshot { get; set; }
    }

    // SON V8.4 Autonomous Multi-Application Computer Use DTOs
    public sealed class MultiAppDialogAlertDto
    {
        [JsonPropertyName("hwnd")] public long Hwnd { get; set; }
        [JsonPropertyName("title")] public string Title { get; set; } = string.Empty;
        [JsonPropertyName("class_name")] public string ClassName { get; set; } = string.Empty;
        [JsonPropertyName("reason")] public string Reason { get; set; } = string.Empty;
        [JsonPropertyName("detected_buttons")] public List<string> DetectedButtons { get; set; } = new();
        [JsonPropertyName("requires_user_decision")] public bool RequiresUserDecision { get; set; }
    }

    public sealed class MultiAppStepDto
    {
        [JsonPropertyName("index")] public int Index { get; set; }
        [JsonPropertyName("app_kind")] public string AppKind { get; set; } = string.Empty;
        [JsonPropertyName("capability")] public string Capability { get; set; } = string.Empty;
        [JsonPropertyName("tool_name")] public string ToolName { get; set; } = string.Empty;
        [JsonPropertyName("description")] public string Description { get; set; } = string.Empty;
        [JsonPropertyName("perception_source")] public string PerceptionSource { get; set; } = string.Empty;
        [JsonPropertyName("requires_approval")] public bool RequiresApproval { get; set; }
        [JsonPropertyName("status")] public string Status { get; set; } = "pending";
        [JsonPropertyName("retry_count")] public uint RetryCount { get; set; }
        [JsonPropertyName("max_retries")] public uint MaxRetries { get; set; }
        [JsonPropertyName("verified")] public bool Verified { get; set; }
        [JsonPropertyName("evidence")] public string? Evidence { get; set; }
        [JsonPropertyName("error_reason")] public string? ErrorReason { get; set; }
        [JsonPropertyName("updated_at_ms")] public ulong UpdatedAtMs { get; set; }
    }

    public sealed class MultiAppTaskDto
    {
        [JsonPropertyName("task_id")] public string TaskId { get; set; } = string.Empty;
        [JsonPropertyName("workflow_id")] public string WorkflowId { get; set; } = string.Empty;
        [JsonPropertyName("workflow_kind")] public string WorkflowKind { get; set; } = string.Empty;
        [JsonPropertyName("goal")] public string Goal { get; set; } = string.Empty;
        [JsonPropertyName("status")] public string Status { get; set; } = "idle";
        [JsonPropertyName("approval_id")] public string? ApprovalId { get; set; }
        [JsonPropertyName("current_step_index")] public int CurrentStepIndex { get; set; }
        [JsonPropertyName("active_app")] public string ActiveApp { get; set; } = string.Empty;
        [JsonPropertyName("foreground_window")] public string ForegroundWindow { get; set; } = string.Empty;
        [JsonPropertyName("perception_source")] public string PerceptionSource { get; set; } = string.Empty;
        [JsonPropertyName("target_path")] public string? TargetPath { get; set; }
        [JsonPropertyName("target_hwnd")] public long? TargetHwnd { get; set; }
        [JsonPropertyName("content_sha256")] public string? ContentSha256 { get; set; }
        [JsonPropertyName("approval_preview")] public string? ApprovalPreview { get; set; }
        [JsonPropertyName("dialog_alert")] public MultiAppDialogAlertDto? DialogAlert { get; set; }
        [JsonPropertyName("recovery_note")] public string? RecoveryNote { get; set; }
        [JsonPropertyName("steps")] public List<MultiAppStepDto> Steps { get; set; } = new();
        [JsonPropertyName("updated_at_utc")] public string UpdatedAtUtc { get; set; } = string.Empty;
    }

    public sealed class MultiAppStatusDto
    {
        [JsonPropertyName("status")] public string Status { get; set; } = string.Empty;
        [JsonPropertyName("active_app")] public string ActiveApp { get; set; } = string.Empty;
        [JsonPropertyName("active_app_label")] public string ActiveAppLabel { get; set; } = "Unknown";
        [JsonPropertyName("foreground_window")] public string ForegroundWindow { get; set; } = string.Empty;
        [JsonPropertyName("dialog_alert")] public MultiAppDialogAlertDto? DialogAlert { get; set; }
        [JsonPropertyName("recovery_required_count")] public int RecoveryRequiredCount { get; set; }
        [JsonPropertyName("task")] public MultiAppTaskDto? Task { get; set; }
    }

    public sealed class MultiAppActionResultDto
    {
        [JsonPropertyName("status")] public string Status { get; set; } = string.Empty;
        [JsonPropertyName("verified")] public bool Verified { get; set; }
        [JsonPropertyName("error")] public string? Error { get; set; }
        [JsonPropertyName("model_used")] public string? ModelUsed { get; set; }
        [JsonPropertyName("planning_ms")] public double PlanningMs { get; set; }
        [JsonPropertyName("execution_ms")] public double ExecutionMs { get; set; }
        [JsonPropertyName("verify_ms")] public double VerifyMs { get; set; }
        [JsonPropertyName("cleared_tasks")] public int ClearedTasks { get; set; }
        [JsonPropertyName("dialog_alert")] public MultiAppDialogAlertDto? DialogAlert { get; set; }
        [JsonPropertyName("task")] public MultiAppTaskDto? Task { get; set; }
    }
}
