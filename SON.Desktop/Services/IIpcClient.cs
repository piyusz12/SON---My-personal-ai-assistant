// SON.Desktop/Services/IIpcClient.cs — IPC Client Interface
using System;
using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using SON.Desktop.Models;

namespace SON.Desktop.Services
{
    public interface IIpcClient : IDisposable
    {
        bool IsConnected { get; }
        string? ActiveSessionId { get; }
        string? ActiveUserId { get; }
        string? ActiveModel { get; }
        string? AuthToken { get; set; }

        event EventHandler<bool>? ConnectionChanged;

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
        Task<BrowserSessionDto?> CreateBrowserSessionAsync(string? preferredBrowser = null, bool headless = false, string? profileName = null, CancellationToken cancellationToken = default);
    }
}

