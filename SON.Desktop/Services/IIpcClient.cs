// SON.Desktop/Services/IIpcClient.cs — IPC Client Interface
//
// Architectural role in SON.Desktop:
//   - Defines the async RPC contract between WPF ViewModels/services and the native Rust backend (`son-backend.exe`).
//   - Groups IPC operations by capability area: session handshake, chat, hardware/runtime governor, security/approvals,
//     memory, vision, voice, durable workflows (V4), browser & computer use (V4.1), background automation (V4.2),
//     self-healing diagnostics & support bundles (V4.5), and model/voice device listings (V4.6).
using System;
using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using SON.Desktop.Models;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Abstraction over the length-prefixed Named Pipe JSON IPC channel to the SON backend.
    /// </summary>
    public interface IIpcClient : IDisposable
    {
        /// <summary>Gets whether the primary IPC pipe slot is currently connected.</summary>
        bool IsConnected { get; }
        /// <summary>Gets the active backend session identifier assigned during handshake.</summary>
        string? ActiveSessionId { get; }
        /// <summary>Gets the authenticated user ID for the active session.</summary>
        string? ActiveUserId { get; }
        /// <summary>Gets the active LLM model name reported by the backend.</summary>
        string? ActiveModel { get; }
        /// <summary>Gets or sets the ephemeral shared-secret token sent during pipe handshake.</summary>
        string? AuthToken { get; set; }

        /// <summary>Raised when the primary IPC pipe transitions between connected and disconnected states.</summary>
        event EventHandler<bool>? ConnectionChanged;

        /// <summary>Raised whenever the backend active LLM model changes (handshake, model_list, or model_set).</summary>
        event EventHandler<string>? ActiveModelChanged
        {
            add { }
            remove { }
        }

        Task<bool> ConnectAsync(CancellationToken cancellationToken = default);
        Task DisconnectAsync();

        Task<HandshakeResult?> HandshakeAsync(string requestedUser = "usr_primary", CancellationToken cancellationToken = default);
        Task<ChatResult?> SendChatAsync(string prompt, string? conversationId = null, CancellationToken cancellationToken = default);
        Task<HardwareTelemetryResult?> GetTelemetryAsync(CancellationToken cancellationToken = default);
        Task<SecurityStatusResult?> GetSecurityStatusAsync(CancellationToken cancellationToken = default);
        Task<List<ApprovalItem>> GetPendingApprovalsAsync(CancellationToken cancellationToken = default);
        Task<bool> ResolveApprovalAsync(string approvalId, bool approved, string approver = "Dad", CancellationToken cancellationToken = default);
        Task<List<MemoryFactItem>> GetMemoryFactsAsync(string? category = null, CancellationToken cancellationToken = default);
        Task<bool> AddMemoryFactAsync(string fact, string category = "general", CancellationToken cancellationToken = default);
        Task<bool> DeleteMemoryFactAsync(int factId, CancellationToken cancellationToken = default);
        Task<string?> AnalyzeVisionAsync(string imagePath, string prompt, string mode = "general", CancellationToken cancellationToken = default);
        Task<(bool Success, string Output)> ExecuteTaskCommandAsync(string command, CancellationToken cancellationToken = default);
        Task<(bool Success, string Output)> RunAutomationAsync(string automationId, CancellationToken cancellationToken = default);
        Task<(bool Success, string Transcript, string Response)> VoiceListenAsync(int maxSeconds = 8, CancellationToken cancellationToken = default);
        Task<bool> VoiceStopAsync(CancellationToken cancellationToken = default);
        Task<bool> SetActiveModelAsync(string modelName, CancellationToken cancellationToken = default);
        Task<(bool Enabled, string PrivacyMode, int DeviceCount)> GetCameraStatusAsync(CancellationToken cancellationToken = default);
        Task<bool> SetCameraEnabledAsync(bool enabled, CancellationToken cancellationToken = default);

        // SON V4 Durable Workflow IPC Operations
        Task<WorkflowListResultDto?> ListWorkflowsAsync(string? stateFilter = null, int limit = 50, CancellationToken cancellationToken = default);
        Task<WorkflowDetailDto?> CreateWorkflowAsync(string objective, bool autoPlan = true, bool autoExecute = false, CancellationToken cancellationToken = default);
        Task<WorkflowDetailDto?> PlanWorkflowAsync(string workflowId, bool autoExecute = false, bool isRevision = false, CancellationToken cancellationToken = default);
        Task<WorkflowDetailDto?> GetWorkflowAsync(string workflowId, CancellationToken cancellationToken = default);
        Task<WorkflowDetailDto?> ApproveWorkflowStepAsync(string workflowId, string approvalId, bool autoResume = true, CancellationToken cancellationToken = default);
        Task<WorkflowDetailDto?> RejectWorkflowStepAsync(string workflowId, string approvalId, string? reason = null, CancellationToken cancellationToken = default);
        Task<WorkflowDetailDto?> PauseWorkflowAsync(string workflowId, CancellationToken cancellationToken = default);
        Task<WorkflowDetailDto?> ResumeWorkflowAsync(string workflowId, CancellationToken cancellationToken = default);
        Task<WorkflowDetailDto?> CancelWorkflowAsync(string workflowId, CancellationToken cancellationToken = default);
        Task<WorkflowDetailDto?> RetryWorkflowStepAsync(string workflowId, string stepId, bool autoResume = true, CancellationToken cancellationToken = default);
        Task<List<WorkflowEventDto>> GetWorkflowEventsAsync(string workflowId, long sinceSeq = 0, CancellationToken cancellationToken = default);

        // SON V4.1 Browser & Multi-Application Computer Use IPC Operations
        Task<ComputerUseStatusDto?> GetComputerUseStatusAsync(CancellationToken cancellationToken = default);
        Task<List<BrowserTabDto>> ListBrowserTabsAsync(string sessionId, CancellationToken cancellationToken = default);
        Task<PageObservationDto?> InspectBrowserTabAsync(string sessionId, string? tabId = null, CancellationToken cancellationToken = default);
        Task<bool> CloseBrowserSessionAsync(string sessionId, CancellationToken cancellationToken = default);
        Task<WindowInspectionReportDto?> InspectWindowAsync(string windowQuery, CancellationToken cancellationToken = default);
        Task<ComputerCaptureResultDto?> CaptureWindowAsync(string windowQuery, CancellationToken cancellationToken = default);

        // SON V4.2 Persistent Background Agent & Scheduler IPC Operations
        Task<AutomationStatusResponseDto?> GetAutomationCenterStatusAsync(CancellationToken cancellationToken = default);
        Task<List<BackgroundRoutineDto>> ListBackgroundRoutinesAsync(CancellationToken cancellationToken = default);
        Task<BackgroundRoutineDto?> CreateBackgroundRoutineAsync(object routineSpec, CancellationToken cancellationToken = default);
        Task<BackgroundRoutineDto?> UpdateBackgroundRoutineAsync(string routineId, object patchSpec, CancellationToken cancellationToken = default);
        Task<bool> DeleteBackgroundRoutineAsync(string routineId, CancellationToken cancellationToken = default);
        Task<BackgroundRoutineDto?> SetRoutineLifecycleAsync(string routineId, string action, CancellationToken cancellationToken = default);
        Task<BackgroundRoutineDto?> DuplicateRoutineAsync(string routineId, CancellationToken cancellationToken = default);
        Task<RoutineRunDto?> RunRoutineNowAsync(string routineId, bool wait = true, CancellationToken cancellationToken = default);
        Task<List<RoutineRunDto>> GetRoutineRunsAsync(string? routineId = null, int limit = 40, CancellationToken cancellationToken = default);
        Task<List<RoutineEventDto>> GetRoutineEventsAsync(string routineId, long sinceId = 0, CancellationToken cancellationToken = default);
        Task<RoutineRunDto?> ApproveRoutineRunAsync(string routineId, string runId, string approvalId, CancellationToken cancellationToken = default);
        Task<RoutineRunDto?> RejectRoutineRunAsync(string routineId, string runId, string approvalId, string? reason = null, CancellationToken cancellationToken = default);
        Task<AutomationEngineStatusDto?> GlobalAutomationControlAsync(string action, CancellationToken cancellationToken = default);
        Task<bool> SetNotificationPreferencesAsync(NotificationPreferencesDto prefs, CancellationToken cancellationToken = default);

        // SON V4.4 Adaptive Resource Governor IPC Operations
        Task<RuntimeStatusDto?> GetRuntimeStatusAsync(CancellationToken cancellationToken = default);
        Task<RuntimeStatusDto?> SetRuntimeModeAsync(string mode, CancellationToken cancellationToken = default);

        // SON V4.5 Self-Healing Health, Diagnostics & Support Bundle Operations
        Task<SystemHealthResponseDto?> GetSystemHealthAsync(CancellationToken cancellationToken = default);
        Task<DiagnosticsSnapshotDto?> GetSystemDiagnosticsAsync(int limit = 100, string? category = null, string? component = null, CancellationToken cancellationToken = default);
        Task<bool> ClearDiagnosticsAsync(CancellationToken cancellationToken = default);
        Task<(bool Success, string Message)> RecoverSubsystemAsync(string component, bool confirmed, CancellationToken cancellationToken = default);
        Task<DiagnosticBundlePreviewDto?> PreviewSupportBundleAsync(CancellationToken cancellationToken = default);
        Task<(bool Success, string Message, string? Path, string? Sha256)> ExportSupportBundleAsync(string path, bool confirmed, CancellationToken cancellationToken = default);

        // SON V4.6 Direct Frontend Bindings to Existing Rust IPC Endpoints
        Task<ModelListResultDto?> ListModelsAsync(CancellationToken cancellationToken = default);
        Task<VoiceDevicesResultDto?> GetVoiceDevicesAsync(CancellationToken cancellationToken = default);
        Task<SttCapabilitiesResultDto?> GetSttCapabilitiesAsync(CancellationToken cancellationToken = default);
        Task<(bool Success, string Backend, bool Interrupted)> VoiceSpeakAsync(string text, CancellationToken cancellationToken = default);

        async Task<VoiceListenOutcomeDto> VoiceListenAdvancedAsync(
            int maxSeconds = 8,
            string? language = null,
            string? inputDevice = null,
            string? outputDevice = null,
            bool speakResponse = true,
            string agentMode = "task",
            bool autoChat = true,
            CancellationToken cancellationToken = default)
        {
            var (ok, tr, rep) = await VoiceListenAsync(maxSeconds, cancellationToken);
            return new VoiceListenOutcomeDto
            {
                Success = ok,
                Transcript = tr,
                Response = rep,
            };
        }

        async Task<(bool Success, string Backend, bool Interrupted, string? FallbackWarning)> VoiceSpeakWithOptionsAsync(
            string text,
            string? language = null,
            string? outputDevice = null,
            CancellationToken cancellationToken = default)
        {
            var (ok, backend, intr) = await VoiceSpeakAsync(text, cancellationToken);
            return (ok, backend, intr, null);
        }
        Task<BrowserSessionDto?> CreateBrowserSessionAsync(string? preferredBrowser = null, bool headless = false, string? profileName = null, CancellationToken cancellationToken = default);

        // SON V4.7 Managed Python Extensions IPC Operations
        Task<PythonRuntimeSnapshotDto?> GetPythonStatusAsync(CancellationToken cancellationToken = default);
        Task<PythonRuntimeSnapshotDto?> RefreshPythonRuntimeAsync(CancellationToken cancellationToken = default);
        Task<(bool Success, PythonWorkerSummaryDto? Worker, string Message)> ControlPythonWorkerAsync(string workerId, string action, CancellationToken cancellationToken = default);
        Task<PythonWorkerInspectDto?> InspectPythonWorkerAsync(string workerId, CancellationToken cancellationToken = default);
        Task<PythonEnvironmentCheckDto?> CheckPythonEnvironmentAsync(string? workerId = null, CancellationToken cancellationToken = default);
        Task<(string? SdkDocPath, string? ReadmePath)> GetPythonDocsAsync(CancellationToken cancellationToken = default);
        Task<(bool Success, string Output, double DurationMs)> InvokePythonWorkerAsync(string workerId, string operation, object args, CancellationToken cancellationToken = default);

        // SON V5.0 Personalized Provider-Agnostic AI Agent Platform Operations
        Task<ChatResult?> SendChatV5Async(string prompt, string? conversationId = null, string? agentMode = null, string? operatingMode = null, string? providerId = null, bool cloudConfirmed = false, CancellationToken cancellationToken = default);
        Task<ChatResult?> SendChatV5StreamAsync(string prompt, string? conversationId, string? agentMode, string? operatingMode, string? providerId, bool cloudConfirmed, Action<ChatStreamWireEventDto> onEvent, CancellationToken cancellationToken = default);
        Task<bool> CancelChatStreamAsync(string streamId, CancellationToken cancellationToken = default);
        Task<ProfileListResultDto?> ListProfilesAsync(CancellationToken cancellationToken = default);
        Task<ProfileRecordDto?> GetActiveProfileAsync(CancellationToken cancellationToken = default);
        Task<ProfileRecordDto?> CreateProfileAsync(string assistantName, string ownerDisplayName, string preset, string operatingMode, CancellationToken cancellationToken = default);
        Task<ProfileRecordDto?> SwitchProfileAsync(string profileId, CancellationToken cancellationToken = default);
        Task<ProfileRecordDto?> RenameAssistantAsync(string name, List<string>? aliases = null, string? profileId = null, CancellationToken cancellationToken = default);
        Task<ProfileRecordDto?> UpdateOnboardingAsync(object payload, CancellationToken cancellationToken = default);
        Task<ProfileRecordDto?> UpdatePrivacyAsync(object payload, CancellationToken cancellationToken = default);
        Task<(bool Success, string? ExportPath, string Message)> ExportProfileAsync(string? profileId = null, string? destinationPath = null, bool confirmed = true, CancellationToken cancellationToken = default);
        Task<(bool Success, string Message)> DeleteProfileAsync(string profileId, bool confirmed = true, CancellationToken cancellationToken = default);

        Task<ProviderListResultDto?> ListProvidersAsync(CancellationToken cancellationToken = default);
        Task<ProviderConfigDto?> UpsertProviderAsync(ProviderConfigDto config, string? apiKey = null, CancellationToken cancellationToken = default);
        Task<bool> SetActiveProviderAsync(string providerId, CancellationToken cancellationToken = default);
        Task<bool> SetTaskRouteAsync(string taskRole, string? providerId, string? model, CancellationToken cancellationToken = default);
        Task<ProviderHealthReportDto?> TestProviderAsync(string providerId, CancellationToken cancellationToken = default);
        Task<bool> ClearProviderKeyAsync(string providerId, CancellationToken cancellationToken = default);
        Task<bool> RemoveProviderAsync(string providerId, CancellationToken cancellationToken = default);
        Task<List<ProviderUsageStatsDto>> GetUsageSnapshotAsync(CancellationToken cancellationToken = default);

        Task<List<ConnectorSummaryDto>> ListConnectorsAsync(CancellationToken cancellationToken = default);
        Task<ConnectorSummaryDto?> ConfigureConnectorAsync(ConnectorSummaryDto cfg, CancellationToken cancellationToken = default);
        Task<OAuthPkceBeginDto?> BeginConnectorOAuthAsync(string connectorId, string? clientId, string redirectUri, CancellationToken cancellationToken = default);
        Task<OAuthPkceBeginDto?> BeginConnectorLoopbackOAuthAsync(string connectorId, string? clientId, int timeoutSecs = 180, CancellationToken cancellationToken = default);
        Task<(OAuthLoopbackStatusDto? Loopback, ConnectorSummaryDto? Connector)> GetConnectorOAuthStatusAsync(string connectorId, string sessionId, CancellationToken cancellationToken = default);
        Task<ConnectorSummaryDto?> CompleteConnectorOAuthAsync(string connectorId, string? clientId, string code, string state, CancellationToken cancellationToken = default);
        Task<ConnectorSummaryDto?> SetConnectorTokenAsync(string connectorId, string token, string? accountLabel = null, CancellationToken cancellationToken = default);
        Task<(bool Connected, string Message)> TestConnectorAsync(string connectorId, CancellationToken cancellationToken = default);
        Task<ConnectorSummaryDto?> DisconnectConnectorAsync(string connectorId, CancellationToken cancellationToken = default);

        Task<List<SkillRecordDto>> ListSkillsAsync(CancellationToken cancellationToken = default);
        Task<bool> SetSkillEnabledAsync(string skillId, bool enabled, CancellationToken cancellationToken = default);
        Task<SkillRecordDto?> InstallSkillAsync(string skillId, string name, string description, string instructions, List<string> triggers, List<string> permissions, CancellationToken cancellationToken = default);
        Task<bool> DeleteSkillAsync(string skillId, CancellationToken cancellationToken = default);

        Task<bool> EditMemoryFactAsync(long id, string fact, string? category = null, CancellationToken cancellationToken = default);
        Task<int> ClearMemoryCategoryAsync(string category, CancellationToken cancellationToken = default);
        Task<bool> SetMemoryEnabledAsync(bool enabled, CancellationToken cancellationToken = default);

        // SON V6 Coworker Extensions
        Task<ConnectorSummaryDto?> SetConnectorPermissionPolicyAsync(string connectorId, string permissionTier, List<string> allowedOperations, CancellationToken cancellationToken = default);
        Task<bool> PinMemoryFactAsync(long id, bool pinned, CancellationToken cancellationToken = default);
        Task<bool> ExcludeMemoryFactAsync(long id, bool excluded, CancellationToken cancellationToken = default);
        Task<List<ProjectDto>> ListProjectsAsync(CancellationToken cancellationToken = default);
        Task<ProjectDto?> CreateProjectAsync(string name, string description, string? workspacePath = null, CancellationToken cancellationToken = default);
        Task<List<GoalDto>> ListGoalsAsync(CancellationToken cancellationToken = default);
        Task<GoalDto?> CreateGoalAsync(string title, string description, string? projectId = null, CancellationToken cancellationToken = default);
        Task<MilestoneDto?> AddMilestoneAsync(string goalId, string title, CancellationToken cancellationToken = default);
        Task<GoalDto?> CompleteMilestoneAsync(string milestoneId, CancellationToken cancellationToken = default);
        Task<GoalExecutionBlueprintDto?> ConvertGoalToPlanAsync(string goalId, CancellationToken cancellationToken = default);
        Task<MonitoringSummaryDto?> GetMonitoringSummaryAsync(CancellationToken cancellationToken = default);
        Task<ArtifactVerificationDto?> VerifyArtifactAsync(string path, CancellationToken cancellationToken = default);
        Task<List<ConversationRecordDto>> ListConversationsAsync(CancellationToken cancellationToken = default);
        Task<ConversationRecordDto?> CreateConversationAsync(string? title = null, string? projectId = null, string? goalId = null, CancellationToken cancellationToken = default);
        Task<List<ConversationMessageRecordDto>> GetConversationMessagesAsync(string conversationId, int limit = 100, CancellationToken cancellationToken = default) => Task.FromResult(new List<ConversationMessageRecordDto>());
        Task<bool> RenameConversationAsync(string conversationId, string title, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<bool> ArchiveConversationAsync(string conversationId, bool archived = true, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<bool> DeleteConversationAsync(string conversationId, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<bool> SetRuntimePostureAsync(string posture, CancellationToken cancellationToken = default);

        // SON V7.0 Live Computer Intelligence IPC Operations (default impls preserve MockIpcClient compatibility)
        Task<LiveSessionSnapshotDto?> GetLiveStatusAsync(CancellationToken cancellationToken = default) => Task.FromResult<LiveSessionSnapshotDto?>(null);
        Task<List<MonitorDescriptorDto>> ListLiveMonitorsAsync(CancellationToken cancellationToken = default) => Task.FromResult(new List<MonitorDescriptorDto>());
        Task<List<LiveSessionSummaryDto>> ListLiveSessionsAsync(int limit = 20, CancellationToken cancellationToken = default) => Task.FromResult(new List<LiveSessionSummaryDto>());
        Task<LiveSessionSnapshotDto?> StartLiveSessionAsync(LiveCaptureSettingsDto? captureSettings = null, LiveAudioSettingsDto? audioSettings = null, CancellationToken cancellationToken = default) => Task.FromResult<LiveSessionSnapshotDto?>(null);
        Task<LiveSessionSnapshotDto?> PauseLiveSessionAsync(string? reason = null, CancellationToken cancellationToken = default) => Task.FromResult<LiveSessionSnapshotDto?>(null);

        // SON V8.0 Autonomous Coworker Project Workspace IPC Operations
        Task<ProjectDetailDto?> GetProjectDetailAsync(string projectId, CancellationToken cancellationToken = default) => Task.FromResult<ProjectDetailDto?>(null);
        Task<bool> SetProjectLifecycleAsync(string projectId, string action, string? summary = null, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<ProjectDto?> UpdateProjectAutonomyAsync(string projectId, int autonomyLevel, CancellationToken cancellationToken = default) => Task.FromResult<ProjectDto?>(null);
        Task<ProjectPlanDraftDto?> PlanProjectAsync(string projectId, bool persist = true, CancellationToken cancellationToken = default) => Task.FromResult<ProjectPlanDraftDto?>(null);
        Task<ProjectArtifactDto?> AttachProjectArtifactAsync(string projectId, string path, string kind = "file", CancellationToken cancellationToken = default) => Task.FromResult<ProjectArtifactDto?>(null);
        Task<ProjectDecisionDto?> AddProjectDecisionAsync(string projectId, string title, string rationale, CancellationToken cancellationToken = default) => Task.FromResult<ProjectDecisionDto?>(null);
        Task<bool> ReconcileProjectAsync(string projectId, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<ProactiveDigestDto?> GetProactiveDigestAsync(CancellationToken cancellationToken = default) => Task.FromResult<ProactiveDigestDto?>(null);
        Task<string?> ExecuteProjectTaskAsync(string projectId, string taskId, bool hasExplicitApproval = false, CancellationToken cancellationToken = default) => Task.FromResult<string?>(null);
        Task<bool> ApproveProjectTaskAsync(string projectId, string taskId, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<bool> RejectProjectTaskAsync(string projectId, string taskId, string? reason = null, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<string?> RetryProjectTaskAsync(string projectId, string taskId, CancellationToken cancellationToken = default) => Task.FromResult<string?>(null);
        Task<bool> VerifyProjectTaskAsync(string projectId, string taskId, string? artifactPath = null, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<bool> CancelProjectTaskAsync(string projectId, string taskId, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<bool> AddProjectMemoryAsync(string projectId, string fact, string memoryScope = "project_knowledge", bool pinned = false, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<bool> DeleteProjectMemoryAsync(string projectId, long memoryId, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<ProactiveSettingsDto?> GetProactiveSettingsAsync(CancellationToken cancellationToken = default) => Task.FromResult<ProactiveSettingsDto?>(null);
        Task<bool> UpdateProactiveSettingsAsync(ProactiveSettingsDto settings, CancellationToken cancellationToken = default) => Task.FromResult(false);
        Task<LiveSessionSnapshotDto?> ResumeLiveSessionAsync(CancellationToken cancellationToken = default) => Task.FromResult<LiveSessionSnapshotDto?>(null);
        Task<LiveSessionSnapshotDto?> TakeLiveControlAsync(string? reason = null, CancellationToken cancellationToken = default) => Task.FromResult<LiveSessionSnapshotDto?>(null);
        Task<LiveSessionSnapshotDto?> StopLiveSessionAsync(string? reason = null, CancellationToken cancellationToken = default) => Task.FromResult<LiveSessionSnapshotDto?>(null);
        Task<LiveKillResultDto?> TriggerLiveKillSwitchAsync(string? reason = null, CancellationToken cancellationToken = default) => Task.FromResult<LiveKillResultDto?>(null);
        Task<LiveSessionSnapshotDto?> RecoverLiveSessionAsync(CancellationToken cancellationToken = default) => Task.FromResult<LiveSessionSnapshotDto?>(null);
        Task<LiveSessionSnapshotDto?> UpdateLiveSettingsAsync(LiveCaptureSettingsDto? captureSettings, LiveAudioSettingsDto? audioSettings, CancellationToken cancellationToken = default) => Task.FromResult<LiveSessionSnapshotDto?>(null);
        Task<LivePreviewFrameDto?> GetLivePreviewAsync(CancellationToken cancellationToken = default) => Task.FromResult<LivePreviewFrameDto?>(null);
        Task<DesktopObservationDto?> ObserveLiveOnceAsync(bool capturePixels = true, bool useVisionModel = false, CancellationToken cancellationToken = default) => Task.FromResult<DesktopObservationDto?>(null);
        Task<PartialPreparationDto?> SendLivePartialTranscriptAsync(string text, CancellationToken cancellationToken = default) => Task.FromResult<PartialPreparationDto?>(null);
        Task<LiveTaskResultDto?> SendLiveVoiceCommandAsync(string text, CancellationToken cancellationToken = default) => Task.FromResult<LiveTaskResultDto?>(null);
        Task<LiveTaskResultDto?> SubmitLiveTaskAsync(string goal, string? conversationId = null, CancellationToken cancellationToken = default) => Task.FromResult<LiveTaskResultDto?>(null);

        // SON V8.2 Project Skydive Multimodal Session IPC Operations
        Task<MultimodalStatusDto?> GetMultimodalStatusAsync(CancellationToken cancellationToken = default) => Task.FromResult<MultimodalStatusDto?>(null);
        Task<MultimodalStatusDto?> SetLiveMicMutedAsync(bool muted, CancellationToken cancellationToken = default) => Task.FromResult<MultimodalStatusDto?>(null);
        Task<MultimodalStatusDto?> StopLiveGenerationAsync(CancellationToken cancellationToken = default) => Task.FromResult<MultimodalStatusDto?>(null);
        Task<MultimodalAskResultDto?> AskMultimodalAsync(string question, bool speak = false, bool forceVision = false, string source = "text", string mode = "auto", CancellationToken cancellationToken = default) => Task.FromResult<MultimodalAskResultDto?>(null);

        // SON V8.3 Live Workflow Plan, Approval & Verified Artifact IPC Operations
        Task<LivePlanWorkflowResultDto?> PlanLiveWorkflowAsync(string goal, string workflowKind, string? outputFolder, string? filename = null, string? documentPath = null, bool forceVision = false, string source = "text", bool useLlm = true, string? browserSessionId = null, bool requireBrowserCdp = false, CancellationToken cancellationToken = default) => Task.FromResult<LivePlanWorkflowResultDto?>(null);
        Task<LiveResolveApprovalResultDto?> ResolveLiveWorkflowApprovalAsync(string? planId, string? approvalId, bool approved, CancellationToken cancellationToken = default) => Task.FromResult<LiveResolveApprovalResultDto?>(null);

        // SON V8.3.1 Policy-Gated Browser Navigation IPC Operations
        Task<BrowserSessionInfoDto?> CreateBrowserSessionWithPolicyAsync(bool headless = true, List<string>? allowedLocalOrigins = null, List<string>? allowedDomains = null, CancellationToken cancellationToken = default) => Task.FromResult<BrowserSessionInfoDto?>(null);
        Task<BrowserNavigateResultDto?> NavigateBrowserAsync(string sessionId, string url, string? tabId = null, double timeoutSecs = 15.0, CancellationToken cancellationToken = default) => Task.FromResult<BrowserNavigateResultDto?>(null);

        // SON V8.4 Multi-Application Computer Use IPC Operations
        Task<MultiAppStatusDto?> GetMultiAppStatusAsync(CancellationToken cancellationToken = default) => Task.FromResult<MultiAppStatusDto?>(null);
        Task<MultiAppActionResultDto?> PlanMultiAppAsync(string goal, string workflowKind, string? outputFolder, string? filename = null, string? documentPath = null, string? browserSessionId = null, bool useLlm = true, CancellationToken cancellationToken = default) => Task.FromResult<MultiAppActionResultDto?>(null);
        Task<MultiAppActionResultDto?> ResolveMultiAppApprovalAsync(bool approved, bool openNotepad = false, CancellationToken cancellationToken = default) => Task.FromResult<MultiAppActionResultDto?>(null);
        Task<MultiAppActionResultDto?> CancelMultiAppAsync(CancellationToken cancellationToken = default) => Task.FromResult<MultiAppActionResultDto?>(null);
        Task<MultiAppActionResultDto?> RecoverMultiAppAsync(CancellationToken cancellationToken = default) => Task.FromResult<MultiAppActionResultDto?>(null);
    }
}

