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
    }
}

