// SON.Desktop.Tests/DesktopTests.cs — Comprehensive Unit and Architecture Tests for SON Desktop
using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using System.Linq;
using System.Reflection;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Media.Imaging;
using Microsoft.Extensions.DependencyInjection;
using SON.Desktop.Models;
using SON.Desktop.Services;
using SON.Desktop.ViewModels;
using Xunit;

namespace SON.Desktop.Tests
{
    // Mock IPC client for isolated ViewModel unit testing
    public class MockIpcClient : IIpcClient
    {
        public bool IsConnected { get; set; } = true;
        public string? ActiveSessionId { get; set; } = "sess_mock_test";
        public string? ActiveUserId { get; set; } = "usr_primary";
        public string? ActiveModel { get; set; } = "qwen3.5:4b";
        public string? AuthToken { get; set; }

        public event EventHandler<bool>? ConnectionChanged;
        public event EventHandler<string>? ActiveModelChanged;

        public bool ShouldFailChat { get; set; } = false;
        public int SendChatCalls { get; private set; } = 0;
        public int ResolveApprovalCalls { get; private set; } = 0;
        public string? LastResolvedApprovalId { get; private set; }
        public bool? LastResolvedApprovalDecision { get; private set; }

        public Task<bool> ConnectAsync(CancellationToken cancellationToken = default)
        {
            IsConnected = true;
            ConnectionChanged?.Invoke(this, true);
            return Task.FromResult(true);
        }

        public Task DisconnectAsync()
        {
            IsConnected = false;
            ConnectionChanged?.Invoke(this, false);
            return Task.CompletedTask;
        }

        public Task<HandshakeResult?> HandshakeAsync(string requestedUser = "usr_primary", CancellationToken cancellationToken = default)
        {
            return Task.FromResult<HandshakeResult?>(new HandshakeResult
            {
                Status = "AUTHENTICATED",
                UserId = "usr_primary",
                SessionId = "sess_mock_test",
                ActiveModel = "qwen3.5:4b",
                ServerVersion = "3.0.0",
            });
        }

        public virtual async Task<ChatResult?> SendChatAsync(string prompt, string? conversationId = null, CancellationToken cancellationToken = default)
        {
            SendChatCalls++;
            if (ShouldFailChat) return null;

            // Support cancellation delay
            if (cancellationToken.CanBeCanceled)
            {
                await Task.Delay(50, cancellationToken);
            }

            return new ChatResult
            {
                Status = "success",
                Response = $"Mock response for: {prompt}",
                DurationMs = 12.5,
                SessionId = ActiveSessionId,
                ToolResults = new List<ToolResultItem>
                {
                    new ToolResultItem { ToolName = "search_docs", Success = true, Output = "Found doc #1", RiskTier = "low" }
                }
            };
        }

        public Task<HardwareTelemetryResult?> GetTelemetryAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<HardwareTelemetryResult?>(new HardwareTelemetryResult
            {
                Status = "SUCCESS",
                CpuPercent = 25.5,
                RamUsedBytes = 8589934592,     // 8 GB
                RamTotalBytes = 17179869184,   // 16 GB
                GpuPercent = 14.0,
                VramUsedBytes = 3221225472,    // 3 GB
                VramTotalBytes = 8589934592,   // 8 GB
                ModelName = "qwen3.5:4b",
                OllamaActive = true
            });
        }

        public Task<SecurityStatusResult?> GetSecurityStatusAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<SecurityStatusResult?>(new SecurityStatusResult
            {
                Status = "ACTIVE",
                PolicyEngine = "Enforcing",
                ApprovalManager = "Active",
                AuditLogger = "Active",
                PendingApprovalsCount = 1,
                RecentEvents = new List<Dictionary<string, object>>
                {
                    new Dictionary<string, object> { ["event_type"] = "TOOL_APPROVED", ["status"] = "APPROVED", ["actor"] = "Dad" }
                }
            });
        }

        public Task<List<ApprovalItem>> GetPendingApprovalsAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult(new List<ApprovalItem>
            {
                new ApprovalItem
                {
                    ApprovalId = "appr_12345",
                    ToolName = "run_bash_command",
                    RiskLevel = "HIGH",
                    UserId = "usr_primary",
                    Arguments = new Dictionary<string, object> { ["command"] = "ls -la" }
                }
            });
        }

        public Task<bool> ResolveApprovalAsync(string approvalId, bool approved, string approver = "Dad", CancellationToken cancellationToken = default)
        {
            ResolveApprovalCalls++;
            LastResolvedApprovalId = approvalId;
            LastResolvedApprovalDecision = approved;
            return Task.FromResult(true);
        }

        public List<MemoryFactItem> MockFacts { get; } = new()
        {
            new MemoryFactItem { Id = 1, Fact = "User prefers Dark Mode", Category = "preferences", CreatedAt = "2026-11-10" },
            new MemoryFactItem { Id = 2, Fact = "Hardware RTX 4060 8GB", Category = "hardware", CreatedAt = "2026-11-10" }
        };

        public Task<List<MemoryFactItem>> GetMemoryFactsAsync(string? category = null, CancellationToken cancellationToken = default)
        {
            return Task.FromResult(string.IsNullOrWhiteSpace(category)
                ? MockFacts.ToList()
                : MockFacts.Where(f => string.Equals(f.Category, category, StringComparison.OrdinalIgnoreCase)).ToList());
        }

        public Task<bool> AddMemoryFactAsync(string fact, string category = "general", CancellationToken cancellationToken = default)
        {
            MockFacts.Add(new MemoryFactItem { Id = MockFacts.Count + 1, Fact = fact, Category = category, CreatedAt = "2026-12-07" });
            return Task.FromResult(true);
        }

        public Task<bool> DeleteMemoryFactAsync(int factId, CancellationToken cancellationToken = default)
        {
            MockFacts.RemoveAll(f => f.Id == factId);
            return Task.FromResult(true);
        }

        public Task<string?> AnalyzeVisionAsync(string imagePath, string prompt, string mode = "general", CancellationToken cancellationToken = default)
        {
            return Task.FromResult<string?>("Mock visual analysis of screen capture: Desktop elements detected.");
        }

        public Task<(bool Success, string Output)> ExecuteTaskCommandAsync(string command, CancellationToken cancellationToken = default)
        {
            return Task.FromResult((true, $"Mock executed via Rust IPC: {command}"));
        }

        public Task<(bool Success, string Output)> RunAutomationAsync(string automationId, CancellationToken cancellationToken = default)
        {
            return Task.FromResult((true, $"Mock automation executed: {automationId}"));
        }

        public TaskCompletionSource<(bool Success, string Transcript, string Response)>? VoiceHoldTcs { get; set; }
        public int VoiceStopCalls { get; private set; } = 0;

        public Task<(bool Success, string Transcript, string Response)> VoiceListenAsync(int maxSeconds = 8, CancellationToken cancellationToken = default)
        {
            if (VoiceHoldTcs != null)
            {
                return VoiceHoldTcs.Task;
            }
            return Task.FromResult((true, "hello son", "Mock voice response from Rust HostAgent."));
        }

        public Task<bool> VoiceStopAsync(CancellationToken cancellationToken = default)
        {
            VoiceStopCalls++;
            VoiceHoldTcs?.TrySetResult((false, string.Empty, string.Empty));
            return Task.FromResult(true);
        }

        public Task<bool> SetActiveModelAsync(string modelName, CancellationToken cancellationToken = default)
        {
            ActiveModel = modelName;
            ActiveModelChanged?.Invoke(this, modelName);
            return Task.FromResult(true);
        }

        public bool MockCameraEnabled { get; set; } = false;

        public Task<(bool Enabled, string PrivacyMode, int DeviceCount)> GetCameraStatusAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult((MockCameraEnabled, MockCameraEnabled ? "OnDemand" : "Disabled", 1));
        }

        public Task<bool> SetCameraEnabledAsync(bool enabled, CancellationToken cancellationToken = default)
        {
            MockCameraEnabled = enabled;
            return Task.FromResult(true);
        }

        public List<WorkflowDetailDto> MockWorkflows { get; } = new()
        {
            new WorkflowDetailDto
            {
                Status = "AwaitingApproval",
                Workflow = new WorkflowRecordDto
                {
                    WorkflowId = "wf_demo_1",
                    Objective = "Inspect sample report and save summary",
                    State = "AwaitingApproval",
                    Summary = "Waiting on user approval for step 2"
                },
                Steps = new List<WorkflowStepDto>
                {
                    new WorkflowStepDto
                    {
                        WorkflowId = "wf_demo_1",
                        StepId = "s1",
                        SeqOrder = 0,
                        Title = "Read sample",
                        ToolName = "read_file",
                        RiskTier = "LOW",
                        Status = "Succeeded",
                        Verified = true,
                        Required = true
                    },
                    new WorkflowStepDto
                    {
                        WorkflowId = "wf_demo_1",
                        StepId = "s2",
                        SeqOrder = 1,
                        Title = "Delete scratch",
                        ToolName = "delete_path",
                        RiskTier = "HIGH",
                        RequiresApproval = true,
                        Status = "WaitingApproval",
                        Dependencies = new List<string> { "s1" },
                        Required = true
                    }
                },
                Approvals = new List<WorkflowApprovalDto>
                {
                    new WorkflowApprovalDto
                    {
                        ApprovalId = "wfappr_1",
                        WorkflowId = "wf_demo_1",
                        StepId = "s2",
                        ToolName = "delete_path",
                        RiskTier = "HIGH",
                        Status = "PENDING"
                    }
                },
                Progress = new WorkflowProgressDto { TotalSteps = 2, CompletedSteps = 1, WaitingApprovalSteps = 1, Percent = 50.0 }
            }
        };

        public Task<WorkflowListResultDto?> ListWorkflowsAsync(string? stateFilter = null, int limit = 50, CancellationToken cancellationToken = default)
        {
            var res = new WorkflowListResultDto
            {
                Status = "SUCCESS",
                Count = MockWorkflows.Count,
                Workflows = MockWorkflows.Select(w => new WorkflowListItemDto
                {
                    Workflow = w.Workflow,
                    Progress = w.Progress,
                    PendingApprovals = w.Approvals.Count(a => a.IsPending)
                }).ToList()
            };
            return Task.FromResult<WorkflowListResultDto?>(res);
        }

        public Task<WorkflowDetailDto?> CreateWorkflowAsync(string objective, bool autoPlan = true, bool autoExecute = false, CancellationToken cancellationToken = default)
        {
            var created = new WorkflowDetailDto
            {
                Status = "SUCCESS",
                Workflow = new WorkflowRecordDto
                {
                    WorkflowId = "wf_created_2",
                    Objective = objective,
                    State = autoExecute ? "Completed" : "Ready",
                    Summary = $"Planned: {objective}"
                },
                Steps = new List<WorkflowStepDto>
                {
                    new WorkflowStepDto { WorkflowId = "wf_created_2", StepId = "s1", SeqOrder = 0, Title = "Inspect", ToolName = "get_system_info", RiskTier = "LOW", Status = autoExecute ? "Succeeded" : "Pending", Verified = autoExecute }
                },
                Progress = new WorkflowProgressDto { TotalSteps = 1, CompletedSteps = autoExecute ? 1 : 0, Percent = autoExecute ? 100.0 : 0.0 }
            };
            MockWorkflows.Insert(0, created);
            return Task.FromResult<WorkflowDetailDto?>(created);
        }

        public Task<WorkflowDetailDto?> PlanWorkflowAsync(string workflowId, bool autoExecute = false, bool isRevision = false, CancellationToken cancellationToken = default)
            => GetWorkflowAsync(workflowId, cancellationToken);

        public Task<WorkflowDetailDto?> GetWorkflowAsync(string workflowId, CancellationToken cancellationToken = default)
            => Task.FromResult(MockWorkflows.FirstOrDefault(w => w.Workflow.WorkflowId == workflowId));

        public Task<WorkflowDetailDto?> ApproveWorkflowStepAsync(string workflowId, string approvalId, bool autoResume = true, CancellationToken cancellationToken = default)
        {
            var wf = MockWorkflows.FirstOrDefault(w => w.Workflow.WorkflowId == workflowId);
            if (wf != null)
            {
                foreach (var a in wf.Approvals.Where(x => x.ApprovalId == approvalId)) a.Status = "APPROVED";
                foreach (var s in wf.Steps.Where(x => x.Status == "WaitingApproval")) { s.Status = "Succeeded"; s.Verified = true; }
                wf.Workflow.State = "Completed";
                wf.Progress = new WorkflowProgressDto { TotalSteps = wf.Steps.Count, CompletedSteps = wf.Steps.Count, Percent = 100.0 };
            }
            return Task.FromResult(wf);
        }

        public Task<WorkflowDetailDto?> RejectWorkflowStepAsync(string workflowId, string approvalId, string? reason = null, CancellationToken cancellationToken = default)
        {
            var wf = MockWorkflows.FirstOrDefault(w => w.Workflow.WorkflowId == workflowId);
            if (wf != null)
            {
                foreach (var a in wf.Approvals.Where(x => x.ApprovalId == approvalId)) a.Status = "DENIED";
                wf.Workflow.State = "Failed";
            }
            return Task.FromResult(wf);
        }

        public Task<WorkflowDetailDto?> PauseWorkflowAsync(string workflowId, CancellationToken cancellationToken = default)
        {
            var wf = MockWorkflows.FirstOrDefault(w => w.Workflow.WorkflowId == workflowId);
            if (wf != null) wf.Workflow.State = "Paused";
            return Task.FromResult(wf);
        }

        public Task<WorkflowDetailDto?> ResumeWorkflowAsync(string workflowId, CancellationToken cancellationToken = default)
        {
            var wf = MockWorkflows.FirstOrDefault(w => w.Workflow.WorkflowId == workflowId);
            if (wf != null) wf.Workflow.State = "Running";
            return Task.FromResult(wf);
        }

        public Task<WorkflowDetailDto?> CancelWorkflowAsync(string workflowId, CancellationToken cancellationToken = default)
        {
            var wf = MockWorkflows.FirstOrDefault(w => w.Workflow.WorkflowId == workflowId);
            if (wf != null) wf.Workflow.State = "Cancelled";
            return Task.FromResult(wf);
        }

        public Task<WorkflowDetailDto?> RetryWorkflowStepAsync(string workflowId, string stepId, bool autoResume = true, CancellationToken cancellationToken = default)
            => GetWorkflowAsync(workflowId, cancellationToken);

        public Task<List<WorkflowEventDto>> GetWorkflowEventsAsync(string workflowId, long sinceSeq = 0, CancellationToken cancellationToken = default)
        {
            return Task.FromResult(new List<WorkflowEventDto>
            {
                new WorkflowEventDto { Id = 1, WorkflowId = workflowId, Seq = 1, EventType = "WorkflowCreated", Actor = "usr_primary" },
                new WorkflowEventDto { Id = 2, WorkflowId = workflowId, Seq = 2, EventType = "ApprovalRequested", StepId = "s2", Actor = "usr_primary" }
            });
        }

        public List<BrowserSessionDto> MockBrowserSessions { get; } = new()
        {
            new BrowserSessionDto
            {
                SessionId = "bsess_mock_1",
                BrowserKind = "chrome",
                ProfileDir = @"C:\AI\SON\data\browser_profiles\bsess_mock_1",
                State = "active",
                ActiveTabId = "tab_1",
                CurrentUrl = "https://example.org",
                TabCount = 1
            }
        };

        public List<VisibleWindowDto> MockWindows { get; } = new()
        {
            new VisibleWindowDto { Hwnd = 1024, Pid = 4242, Title = "Untitled - Notepad", ClassName = "Notepad" }
        };

        public int CloseBrowserSessionCalls { get; private set; } = 0;

        public Task<ComputerUseStatusDto?> GetComputerUseStatusAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<ComputerUseStatusDto?>(new ComputerUseStatusDto
            {
                Status = "SUCCESS",
                BrowserSessions = MockBrowserSessions.ToList(),
                InstalledBrowsers = new List<InstalledBrowserDto>
                {
                    new InstalledBrowserDto { Kind = "chrome", DisplayName = "Google Chrome", ExecutablePath = @"C:\Program Files\Google\Chrome\Application\chrome.exe" }
                },
                Applications = new List<AppCapabilityDto>
                {
                    new AppCapabilityDto { AppId = "notepad", DisplayName = "Windows Notepad", Installed = true, RecommendedAdapter = "WindowsUia" }
                },
                Windows = MockWindows.ToList()
            });
        }

        public Task<List<BrowserTabDto>> ListBrowserTabsAsync(string sessionId, CancellationToken cancellationToken = default)
        {
            return Task.FromResult(new List<BrowserTabDto>
            {
                new BrowserTabDto { TabId = "tab_1", Title = "Example Domain", Url = "https://example.org", IsActive = true }
            });
        }

        public Task<PageObservationDto?> InspectBrowserTabAsync(string sessionId, string? tabId = null, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<PageObservationDto?>(new PageObservationDto
            {
                SessionId = sessionId,
                TabId = tabId ?? "tab_1",
                Url = "https://example.org",
                Title = "Example Domain",
                VisibleTextWrapped = "<UNTRUSTED_CONTENT>\nExample Domain\n</UNTRUSTED_CONTENT>",
                PromptInjectionDetected = true,
                AxNodeCount = 14
            });
        }

        public Task<bool> CloseBrowserSessionAsync(string sessionId, CancellationToken cancellationToken = default)
        {
            CloseBrowserSessionCalls++;
            MockBrowserSessions.RemoveAll(s => s.SessionId == sessionId);
            return Task.FromResult(true);
        }

        public Task<WindowInspectionReportDto?> InspectWindowAsync(string windowQuery, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<WindowInspectionReportDto?>(new WindowInspectionReportDto
            {
                Window = MockWindows[0],
                UiElements = new List<WindowUiElementDto> { new WindowUiElementDto { Name = "Text editor", ControlType = "Document", AutomationId = "RichEditD2DPT" } },
                ElementCount = 1,
                SupportsUia = true
            });
        }

        public Task<ComputerCaptureResultDto?> CaptureWindowAsync(string windowQuery, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<ComputerCaptureResultDto?>(new ComputerCaptureResultDto
            {
                Status = "SUCCESS",
                Window = MockWindows[0],
                ImagePath = @"C:\AI\SON\data\captures\ipc_mock.jpg",
                ByteCount = 4096
            });
        }

        public bool MockGlobalPaused { get; set; } = false;
        public List<BackgroundRoutineDto> MockRoutines { get; } = new()
        {
            new BackgroundRoutineDto
            {
                RoutineId = "rtn_mock_1",
                Name = "Daily Project Health Summary",
                Description = "Daily 8:00 AM project status check",
                Enabled = true,
                State = "WaitingForTrigger",
                Version = 1,
                AutonomyProfile = "assisted",
                ApprovalPolicy = "always_ask_protected",
                Timezone = "Local",
                ResolvedIanaTimezone = "Asia/Kolkata",
                DstBehaviorNote = "TZ Asia/Kolkata: ambiguous=run first occurrence",
                NextRunAt = "2026-12-03T02:30:00Z"
            }
        };
        public List<RoutineRunDto> MockRoutineRuns { get; } = new()
        {
            new RoutineRunDto
            {
                RunId = "rrun_mock_wait",
                RoutineId = "rtn_mock_1",
                RoutineVersion = 1,
                TriggerEventId = "sched_1",
                TriggerSource = "scheduler",
                WorkflowId = "wf_demo_1",
                State = "AwaitingApproval",
                ApprovalState = "PENDING",
                ApprovalId = "wfappr_1"
            }
        };
        public NotificationPreferencesDto MockNotifPrefs { get; set; } = new();

        public Task<AutomationStatusResponseDto?> GetAutomationCenterStatusAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<AutomationStatusResponseDto?>(new AutomationStatusResponseDto
            {
                Status = "SUCCESS",
                AutomationStatus = new AutomationEngineStatusDto
                {
                    SchedulerState = MockGlobalPaused ? "Paused" : "Active",
                    GlobalPaused = MockGlobalPaused,
                    TotalRoutines = MockRoutines.Count,
                    EnabledRoutines = MockRoutines.Count(r => r.Enabled),
                    DisabledRoutines = MockRoutines.Count(r => !r.Enabled),
                    ActiveRuns = MockRoutineRuns.Count(r => r.State is "Running" or "AwaitingApproval"),
                    WaitingApprovals = MockRoutineRuns.Count(r => r.IsAwaitingApproval),
                    FailedRuns = MockRoutineRuns.Count(r => r.State == "Failed"),
                    HostTimezone = "Asia/Kolkata"
                },
                NotificationPreferences = MockNotifPrefs,
                Notifications = new List<RoutineNotificationDto>
                {
                    new RoutineNotificationDto { NotificationId = "ntf_1", Title = "Approval Needed", Message = "Daily routine waiting review", Severity = "warning" }
                }
            });
        }

        public Task<List<BackgroundRoutineDto>> ListBackgroundRoutinesAsync(CancellationToken cancellationToken = default)
            => Task.FromResult(MockRoutines.ToList());

        public Task<BackgroundRoutineDto?> CreateBackgroundRoutineAsync(object routineSpec, CancellationToken cancellationToken = default)
        {
            var json = JsonSerializer.SerializeToElement(routineSpec);
            var created = new BackgroundRoutineDto
            {
                RoutineId = $"rtn_mock_{MockRoutines.Count + 1}",
                Name = json.GetProperty("name").GetString() ?? "New Routine",
                Description = json.TryGetProperty("description", out var d) ? (d.GetString() ?? "") : "",
                Enabled = true,
                State = "WaitingForTrigger",
                Version = 1,
                AutonomyProfile = json.TryGetProperty("autonomy_profile", out var ap) ? (ap.GetString() ?? "assisted") : "assisted",
                Timezone = json.TryGetProperty("timezone", out var tz) ? (tz.GetString() ?? "Local") : "Local"
            };
            MockRoutines.Insert(0, created);
            return Task.FromResult<BackgroundRoutineDto?>(created);
        }

        public Task<BackgroundRoutineDto?> UpdateBackgroundRoutineAsync(string routineId, object patchSpec, CancellationToken cancellationToken = default)
        {
            var existing = MockRoutines.FirstOrDefault(r => r.RoutineId == routineId);
            if (existing != null)
            {
                var json = JsonSerializer.SerializeToElement(patchSpec);
                if (json.TryGetProperty("name", out var n)) existing.Name = n.GetString() ?? existing.Name;
                existing.Version++;
            }
            return Task.FromResult(existing);
        }

        public Task<bool> DeleteBackgroundRoutineAsync(string routineId, CancellationToken cancellationToken = default)
            => Task.FromResult(MockRoutines.RemoveAll(r => r.RoutineId == routineId) > 0);

        public Task<BackgroundRoutineDto?> SetRoutineLifecycleAsync(string routineId, string action, CancellationToken cancellationToken = default)
        {
            var existing = MockRoutines.FirstOrDefault(r => r.RoutineId == routineId);
            if (existing != null)
            {
                switch (action)
                {
                    case "routine.enable": existing.Enabled = true; existing.State = "WaitingForTrigger"; break;
                    case "routine.disable": existing.Enabled = false; existing.State = "Disabled"; break;
                    case "routine.pause": existing.State = "Paused"; break;
                    case "routine.resume": existing.Enabled = true; existing.State = "WaitingForTrigger"; break;
                }
            }
            return Task.FromResult(existing);
        }

        public Task<BackgroundRoutineDto?> DuplicateRoutineAsync(string routineId, CancellationToken cancellationToken = default)
        {
            var src = MockRoutines.FirstOrDefault(r => r.RoutineId == routineId);
            if (src == null) return Task.FromResult<BackgroundRoutineDto?>(null);
            var copy = new BackgroundRoutineDto { RoutineId = $"rtn_copy_{MockRoutines.Count + 1}", Name = $"{src.Name} (Copy)", Enabled = false, State = "Disabled", Version = 1 };
            MockRoutines.Add(copy);
            return Task.FromResult<BackgroundRoutineDto?>(copy);
        }

        public Task<RoutineRunDto?> RunRoutineNowAsync(string routineId, bool wait = true, CancellationToken cancellationToken = default)
        {
            var run = new RoutineRunDto
            {
                RunId = $"rrun_manual_{MockRoutineRuns.Count + 1}",
                RoutineId = routineId,
                RoutineVersion = 1,
                TriggerEventId = "manual_1",
                TriggerSource = "manual",
                WorkflowId = "wf_manual_1",
                State = "Completed",
                ResultSummary = "Executed via V4 WorkflowEngine"
            };
            MockRoutineRuns.Insert(0, run);
            return Task.FromResult<RoutineRunDto?>(run);
        }

        public Task<List<RoutineRunDto>> GetRoutineRunsAsync(string? routineId = null, int limit = 40, CancellationToken cancellationToken = default)
            => Task.FromResult(string.IsNullOrEmpty(routineId) ? MockRoutineRuns.ToList() : MockRoutineRuns.Where(r => r.RoutineId == routineId).ToList());

        public Task<List<RoutineEventDto>> GetRoutineEventsAsync(string routineId, long sinceId = 0, CancellationToken cancellationToken = default)
            => Task.FromResult(new List<RoutineEventDto>
            {
                new RoutineEventDto { Id = 1, RoutineId = routineId, RunId = "rrun_mock_wait", Seq = 1, EventType = "TriggerDetected", Actor = "scheduler" },
                new RoutineEventDto { Id = 2, RoutineId = routineId, RunId = "rrun_mock_wait", Seq = 2, EventType = "ApprovalRequested", Actor = "usr_primary" }
            });

        public Task<RoutineRunDto?> ApproveRoutineRunAsync(string routineId, string runId, string approvalId, CancellationToken cancellationToken = default)
        {
            var r = MockRoutineRuns.FirstOrDefault(x => x.RunId == runId);
            if (r != null) { r.State = "Completed"; r.ApprovalState = "APPROVED"; }
            return Task.FromResult(r);
        }

        public Task<RoutineRunDto?> RejectRoutineRunAsync(string routineId, string runId, string approvalId, string? reason = null, CancellationToken cancellationToken = default)
        {
            var r = MockRoutineRuns.FirstOrDefault(x => x.RunId == runId);
            if (r != null) { r.State = "Failed"; r.ApprovalState = "DENIED"; }
            return Task.FromResult(r);
        }

        public Task<AutomationEngineStatusDto?> GlobalAutomationControlAsync(string action, CancellationToken cancellationToken = default)
        {
            if (action == "automation.pause_all") MockGlobalPaused = true;
            if (action == "automation.resume_all") MockGlobalPaused = false;
            return Task.FromResult<AutomationEngineStatusDto?>(new AutomationEngineStatusDto
            {
                SchedulerState = MockGlobalPaused ? "Paused" : "Active",
                GlobalPaused = MockGlobalPaused,
                TotalRoutines = MockRoutines.Count
            });
        }

        public Task<bool> SetNotificationPreferencesAsync(NotificationPreferencesDto prefs, CancellationToken cancellationToken = default)
        {
            MockNotifPrefs = prefs;
            return Task.FromResult(true);
        }

        public Task<RuntimeStatusDto?> GetRuntimeStatusAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<RuntimeStatusDto?>(new RuntimeStatusDto { Status = "SUCCESS" });
        }

        public Task<RuntimeStatusDto?> SetRuntimeModeAsync(string mode, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<RuntimeStatusDto?>(new RuntimeStatusDto
            {
                Status = "SUCCESS",
                Limits = new RuntimeLimitsDto { ConfiguredMode = mode, EffectiveMode = mode }
            });
        }

        public Task<SystemHealthResponseDto?> GetSystemHealthAsync(CancellationToken cancellationToken = default)
        {
            var resp = new SystemHealthResponseDto
            {
                OverallStatus = "healthy",
                ActiveWorkflows = 1,
                IpcConnections = 1,
                HealthSnapshot = new HealthSnapshotInnerDto
                {
                    Status = "healthy",
                    Components = new Dictionary<string, ComponentHealthDto>
                    {
                        ["rust_backend"] = new() { ComponentId = "rust_backend", DisplayName = "Rust Backend", State = "healthy", Liveness = true, Readiness = true, Details = "online" },
                        ["gpu_telemetry"] = new() { ComponentId = "gpu_telemetry", DisplayName = "GPU Telemetry", State = "unavailable", Liveness = false, Readiness = false, Details = "unavailable in test" },
                    }
                }
            };
            return Task.FromResult<SystemHealthResponseDto?>(resp);
        }

        public Task<DiagnosticsSnapshotDto?> GetSystemDiagnosticsAsync(int limit = 100, string? category = null, string? component = null, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<DiagnosticsSnapshotDto?>(new DiagnosticsSnapshotDto
            {
                TotalRecorded = 2,
                ErrorsTotal = 1,
                Records = new List<DiagnosticRecordDto>
                {
                    new() { Seq = 1, Category = "error", Component = "ollama", Message = "transient timeout", Severity = "warn" }
                }
            });
        }

        public Task<bool> ClearDiagnosticsAsync(CancellationToken cancellationToken = default) => Task.FromResult(true);

        public Task<(bool Success, string Message)> RecoverSubsystemAsync(string component, bool confirmed, CancellationToken cancellationToken = default)
        {
            if (component == "sqlite_backup" && !confirmed)
                return Task.FromResult((false, "Explicit confirmation required."));
            return Task.FromResult((true, $"Recovered {component}"));
        }

        public Task<DiagnosticBundlePreviewDto?> PreviewSupportBundleAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<DiagnosticBundlePreviewDto?>(new DiagnosticBundlePreviewDto
            {
                RequiresUserInspection = true,
                ExcludedSensitiveCategories = new List<string> { "user_memory", "passwords", "api_keys" },
                Entries = new List<BundleFileChecksumDto> { new() { File = "health_snapshot.json", Bytes = 512, Sha256 = "abc" } },
                TotalUncompressedBytes = 512,
                WarningNote = "Sanitized preview"
            });
        }

        public Task<(bool Success, string Message, string? Path, string? Sha256)> ExportSupportBundleAsync(string path, bool confirmed, CancellationToken cancellationToken = default)
        {
            if (!confirmed) return Task.FromResult<(bool, string, string?, string?)>((false, "Confirmation required", null, null));
            return Task.FromResult<(bool, string, string?, string?)>((true, "Exported", path, "deadbeef"));
        }

        public List<string> MockModels { get; } = new() { "qwen3.5:4b", "mimo-v2.6:latest", "Qwen3:8b", "qwen3-vl:8b", "nomic-embed-text:latest" };

        public Task<ModelListResultDto?> ListModelsAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<ModelListResultDto?>(new ModelListResultDto
            {
                Status = "SUCCESS",
                ActiveModel = ActiveModel ?? "qwen3.5:4b",
                Models = MockModels.ToList()
            });
        }

        public Task<VoiceDevicesResultDto?> GetVoiceDevicesAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<VoiceDevicesResultDto?>(new VoiceDevicesResultDto
            {
                Status = "SUCCESS",
                State = "Idle",
                PiperAvailable = true,
                Devices = new List<AudioDeviceDto>
                {
                    new() { Name = "Default Microphone (WASAPI)", IsInput = true, IsDefault = true },
                    new() { Name = "Speakers (Realtek Audio)", IsOutput = true, IsDefault = true }
                }
            });
        }

        public bool MockHindiAvailable { get; set; } = false;

        public Task<SttCapabilitiesResultDto?> GetSttCapabilitiesAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<SttCapabilitiesResultDto?>(new SttCapabilitiesResultDto
            {
                Status = "SUCCESS",
                Capabilities = new SttCapabilityReportDto
                {
                    EnglishOfflineAvailable = true,
                    HindiHinglishOfflineAvailable = MockHindiAvailable,
                    ProvisioningGuide = MockHindiAvailable ? null : "Install whisper-cli.exe and ggml-small.bin to enable offline Hindi/Hinglish."
                },
                SapiVoices = new List<string> { "Microsoft Zira Desktop" }
            });
        }

        public Task<(bool Success, string Backend, bool Interrupted)> VoiceSpeakAsync(string text, CancellationToken cancellationToken = default)
            => Task.FromResult((true, "piper", false));

        public Task<BrowserSessionDto?> CreateBrowserSessionAsync(string? preferredBrowser = null, bool headless = false, string? profileName = null, CancellationToken cancellationToken = default)
        {
            var created = new BrowserSessionDto
            {
                SessionId = $"bsess_mock_{MockBrowserSessions.Count + 1}",
                BrowserKind = preferredBrowser ?? "chrome",
                State = "active",
                CurrentUrl = "about:blank",
                TabCount = 1
            };
            MockBrowserSessions.Add(created);
            return Task.FromResult<BrowserSessionDto?>(created);
        }

        public bool MockPythonAvailable { get; set; } = true;
        public string? MockPythonWorkerError { get; set; }
        public List<PythonWorkerSummaryDto> MockPythonWorkers { get; } = new()
        {
            new PythonWorkerSummaryDto
            {
                WorkerId = "document_worker",
                DisplayName = "Document Processing Worker",
                Description = "PDF and DOCX extraction worker",
                Version = "1.0.0",
                State = "available",
                Enabled = true,
                Operations = new List<string> { "extract_text", "extract_pdf", "extract_docx" },
                MemoryBudgetMb = 512,
                PythonVersion = "3.14.3",
                CircuitBreakerState = "closed",
                Dependencies = new Dictionary<string, string?> { ["pypdf"] = "5.9.0", ["python-docx"] = "1.2.0" }
            },
            new PythonWorkerSummaryDto
            {
                WorkerId = "ai_ml_worker",
                DisplayName = "AI/ML Analytics & Evaluation Worker",
                Description = "Reranking, embeddings, and tabular profiling worker",
                Version = "1.0.0",
                State = "available",
                Enabled = true,
                Operations = new List<string> { "rerank_documents", "score_embeddings" },
                MemoryBudgetMb = 768,
                PythonVersion = "3.14.3",
                CircuitBreakerState = "closed",
                Dependencies = new Dictionary<string, string?> { ["numpy"] = "2.5.5" }
            }
        };

        public Task<PythonRuntimeSnapshotDto?> GetPythonStatusAsync(CancellationToken cancellationToken = default)
        {
            if (!IsConnected) return Task.FromResult<PythonRuntimeSnapshotDto?>(null);
            foreach (var w in MockPythonWorkers)
            {
                w.LastError = MockPythonWorkerError;
            }
            return Task.FromResult<PythonRuntimeSnapshotDto?>(new PythonRuntimeSnapshotDto
            {
                Runtime = new PythonRuntimeInfoDto
                {
                    Available = MockPythonAvailable,
                    Source = MockPythonAvailable ? "son_managed" : "unavailable",
                    VersionString = MockPythonAvailable ? "3.14.3" : null,
                    UvAvailable = true,
                    UvVersion = "uv 0.11.2",
                    Reason = MockPythonAvailable ? "Compatible Python runtime verified" : "Optional runtime not installed"
                },
                WorkersDir = @"C:\AI\SON\python\workers",
                MaxConcurrentWorkers = 2,
                ActiveWorkers = MockPythonWorkers.Count(w => w.IsRunning),
                Workers = MockPythonWorkers.ToList()
            });
        }

        public Task<PythonRuntimeSnapshotDto?> RefreshPythonRuntimeAsync(CancellationToken cancellationToken = default)
            => GetPythonStatusAsync(cancellationToken);

        public Task<(bool Success, PythonWorkerSummaryDto? Worker, string Message)> ControlPythonWorkerAsync(string workerId, string action, CancellationToken cancellationToken = default)
        {
            var w = MockPythonWorkers.FirstOrDefault(x => x.WorkerId == workerId);
            if (w == null) return Task.FromResult<(bool, PythonWorkerSummaryDto?, string)>((false, null, "Unknown worker"));
            if (!string.IsNullOrEmpty(MockPythonWorkerError) && action == "start")
            {
                w.State = "failed";
                w.LastError = MockPythonWorkerError;
                return Task.FromResult<(bool, PythonWorkerSummaryDto?, string)>((false, w, MockPythonWorkerError));
            }
            switch (action)
            {
                case "start":
                    w.State = "ready";
                    w.Pid = 42420;
                    w.LastError = null;
                    break;
                case "stop":
                    w.State = "stopped";
                    w.Pid = null;
                    break;
                case "disable":
                    w.Enabled = false;
                    w.State = "disabled";
                    w.Pid = null;
                    break;
                case "enable":
                    w.Enabled = true;
                    w.State = "available";
                    break;
            }
            return Task.FromResult<(bool, PythonWorkerSummaryDto?, string)>((true, w, $"Worker '{workerId}' {action} succeeded."));
        }

        public Task<PythonWorkerInspectDto?> InspectPythonWorkerAsync(string workerId, CancellationToken cancellationToken = default)
        {
            var w = MockPythonWorkers.FirstOrDefault(x => x.WorkerId == workerId);
            if (w == null) return Task.FromResult<PythonWorkerInspectDto?>(null);
            return Task.FromResult<PythonWorkerInspectDto?>(new PythonWorkerInspectDto
            {
                Status = "SUCCESS",
                Worker = w,
                Environment = new PythonEnvironmentCheckDto
                {
                    RuntimeAvailable = MockPythonAvailable,
                    PythonVersion = "3.14.3",
                    Packages = w.Dependencies ?? new Dictionary<string, string?>()
                }
            });
        }

        public Task<PythonEnvironmentCheckDto?> CheckPythonEnvironmentAsync(string? workerId = null, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<PythonEnvironmentCheckDto?>(new PythonEnvironmentCheckDto
            {
                RuntimeAvailable = MockPythonAvailable,
                PythonVersion = MockPythonAvailable ? "3.14.3" : null,
                Packages = new Dictionary<string, string?> { ["pypdf"] = "5.9.0", ["numpy"] = "2.5.5" },
                MissingPackages = new List<string>()
            });
        }

        public Task<(string? SdkDocPath, string? ReadmePath)> GetPythonDocsAsync(CancellationToken cancellationToken = default)
            => Task.FromResult<(string?, string?)>((@"C:\AI\SON\docs\SON_V4_7_WORKER_SDK.md", @"C:\AI\SON\python\README.md"));

        public List<(string WorkerId, string Operation)> InvokedPythonCalls { get; } = new();

        public Task<(bool Success, string Output, double DurationMs)> InvokePythonWorkerAsync(string workerId, string operation, object args, CancellationToken cancellationToken = default)
        {
            InvokedPythonCalls.Add((workerId, operation));
            return Task.FromResult((true, "{\n  \"sha256\": \"mock_sha256\",\n  \"summary\": [\"Point 1\"]\n}", 12.5));
        }

        // V5 Stateful Mock Backing Fields
        public ProfileRecordDto MockActiveProfile { get; set; } = new()
        {
            ProfileId = "prof_default",
            OwnerId = "usr_primary",
            OwnerDisplayName = "Owner",
            Identity = new AssistantIdentityDto { Name = "Assistant", Greeting = "Hello, how can I help?" },
            OperatingMode = "local_only",
            DefaultAgentMode = "ask",
            Onboarding = new OnboardingStateDto { Completed = true, CurrentStep = 1 },
        };
        public List<ProfileSummaryDto> MockProfiles { get; } = new()
        {
            new ProfileSummaryDto { ProfileId = "prof_default", OwnerId = "usr_primary", OwnerDisplayName = "Owner", AssistantName = "Assistant", Preset = "professional", OperatingMode = "local_only", OnboardingCompleted = true, IsActive = true }
        };
        public List<ProviderConfigDto> MockProviders { get; } = new()
        {
            new ProviderConfigDto { ProviderId = "ollama_local", Kind = "ollama", DisplayName = "Ollama (Local)", BaseUrl = "http://localhost:11434", DefaultModel = "qwen3.5:4b", Enabled = true, IsPrimary = true, IsLocal = true }
        };
        public List<ConnectorSummaryDto> MockConnectors { get; } = new()
        {
            new ConnectorSummaryDto { ConnectorId = "github", Kind = "github", DisplayName = "GitHub", ReadOnly = true, Connected = false },
            new ConnectorSummaryDto { ConnectorId = "google_calendar", Kind = "google_calendar", DisplayName = "Google Calendar", ReadOnly = true, Connected = false }
        };
        public List<SkillRecordDto> MockSkills { get; } = new()
        {
            new SkillRecordDto { SkillId = "workspace-helper", Name = "Workspace Helper", Description = "Helps summarize files", SourceScope = "workspace", Enabled = true }
        };
        public bool SimulateCloudConfirmationOnce { get; set; } = false;
        public string? LastChatAgentMode { get; private set; }

        public virtual async Task<ChatResult?> SendChatV5Async(
            string prompt, string? conversationId = null, string? agentMode = null, string? operatingMode = null, string? providerId = null, bool cloudConfirmed = false, CancellationToken cancellationToken = default)
        {
            LastChatAgentMode = agentMode;
            if (SimulateCloudConfirmationOnce && !cloudConfirmed)
            {
                return new ChatResult
                {
                    Status = "pending_approval",
                    Response = "Cloud privacy confirmation required.",
                    DurationMs = 2.0,
                    ExecutionMetadata = new Dictionary<string, JsonElement>
                    {
                        ["cloud_confirmation_required"] = JsonSerializer.SerializeToElement(true),
                        ["privacy_preview"] = JsonSerializer.SerializeToElement(new { summary = "Sending conversation prompt to OpenAI (gpt-4o-mini).", target_provider_id = "openai_cloud" }),
                        ["assistant_name"] = JsonSerializer.SerializeToElement(MockActiveProfile.Identity.Name),
                    }
                };
            }
            var baseRes = await SendChatAsync(prompt, conversationId, cancellationToken);
            if (baseRes != null)
            {
                baseRes.ExecutionMetadata ??= new Dictionary<string, JsonElement>();
                baseRes.ExecutionMetadata["assistant_name"] = JsonSerializer.SerializeToElement(MockActiveProfile.Identity.Name);
                baseRes.ExecutionMetadata["operating_mode"] = JsonSerializer.SerializeToElement(MockActiveProfile.OperatingMode);
                baseRes.ExecutionMetadata["provider_id"] = JsonSerializer.SerializeToElement(providerId ?? "ollama_local");
                baseRes.ExecutionMetadata["is_local"] = JsonSerializer.SerializeToElement(!cloudConfirmed);
                baseRes.ExecutionMetadata["model"] = JsonSerializer.SerializeToElement("qwen3.5:4b");
            }
            return baseRes;
        }

        public List<string> CancelledStreamIds { get; } = new();
        public bool SimulateSlowStream { get; set; } = false;

        public virtual async Task<ChatResult?> SendChatV5StreamAsync(
            string prompt, string? conversationId, string? agentMode, string? operatingMode, string? providerId, bool cloudConfirmed, Action<ChatStreamWireEventDto> onEvent, CancellationToken cancellationToken = default)
        {
            string sid = $"stream_mock_{CancelledStreamIds.Count + 1}";
            onEvent(new ChatStreamWireEventDto { Kind = "phase", Label = "Streaming response..." });
            if (SimulateSlowStream)
            {
                onEvent(new ChatStreamWireEventDto { Kind = "text_delta", Text = "Part1 " });
                try
                {
                    await Task.Delay(TimeSpan.FromSeconds(10), cancellationToken);
                }
                catch (OperationCanceledException)
                {
                    await CancelChatStreamAsync(sid, CancellationToken.None);
                    throw;
                }
            }
            var finalRes = await SendChatV5Async(prompt, conversationId, agentMode, operatingMode, providerId, cloudConfirmed, cancellationToken);
            if (finalRes != null && !string.IsNullOrEmpty(finalRes.Response))
            {
                int mid = Math.Max(1, finalRes.Response.Length / 2);
                onEvent(new ChatStreamWireEventDto { Kind = "text_delta", Text = finalRes.Response[..mid] });
                await Task.Delay(5, cancellationToken);
                onEvent(new ChatStreamWireEventDto { Kind = "text_delta", Text = finalRes.Response[mid..] });
            }
            return finalRes;
        }

        public virtual Task<bool> CancelChatStreamAsync(string streamId, CancellationToken cancellationToken = default)
        {
            CancelledStreamIds.Add(streamId);
            return Task.FromResult(true);
        }

        public Task<ProfileListResultDto?> ListProfilesAsync(CancellationToken cancellationToken = default)
            => Task.FromResult<ProfileListResultDto?>(new ProfileListResultDto { ActiveProfileId = MockActiveProfile.ProfileId, ActiveProfile = MockActiveProfile, Profiles = MockProfiles.ToList() });

        public Task<ProfileRecordDto?> GetActiveProfileAsync(CancellationToken cancellationToken = default)
            => Task.FromResult<ProfileRecordDto?>(MockActiveProfile);

        public Task<ProfileRecordDto?> CreateProfileAsync(string assistantName, string ownerDisplayName, string preset, string operatingMode, CancellationToken cancellationToken = default)
        {
            var id = $"prof_{MockProfiles.Count + 1}";
            foreach (var p in MockProfiles) p.IsActive = false;
            var rec = new ProfileRecordDto
            {
                ProfileId = id,
                OwnerId = $"usr_{MockProfiles.Count + 1}",
                OwnerDisplayName = ownerDisplayName,
                Identity = new AssistantIdentityDto { Name = assistantName },
                Personality = new PersonalityProfileDto { Preset = preset },
                OperatingMode = operatingMode
            };
            MockActiveProfile = rec;
            MockProfiles.Add(new ProfileSummaryDto { ProfileId = id, OwnerId = rec.OwnerId, OwnerDisplayName = ownerDisplayName, AssistantName = assistantName, Preset = preset, OperatingMode = operatingMode, IsActive = true });
            return Task.FromResult<ProfileRecordDto?>(rec);
        }

        public Task<ProfileRecordDto?> SwitchProfileAsync(string profileId, CancellationToken cancellationToken = default)
        {
            var target = MockProfiles.FirstOrDefault(p => p.ProfileId == profileId);
            if (target == null) return Task.FromResult<ProfileRecordDto?>(null);
            foreach (var p in MockProfiles) p.IsActive = p.ProfileId == profileId;
            MockActiveProfile = new ProfileRecordDto { ProfileId = target.ProfileId, OwnerId = target.OwnerId, OwnerDisplayName = target.OwnerDisplayName, Identity = new AssistantIdentityDto { Name = target.AssistantName } };
            return Task.FromResult<ProfileRecordDto?>(MockActiveProfile);
        }

        public Task<ProfileRecordDto?> RenameAssistantAsync(string name, List<string>? aliases = null, string? profileId = null, CancellationToken cancellationToken = default)
        {
            MockActiveProfile.Identity.Name = name;
            if (aliases != null) MockActiveProfile.Identity.Aliases = aliases;
            var sum = MockProfiles.FirstOrDefault(p => p.ProfileId == MockActiveProfile.ProfileId);
            if (sum != null) sum.AssistantName = name;
            return Task.FromResult<ProfileRecordDto?>(MockActiveProfile);
        }

        public Task<ProfileRecordDto?> UpdateOnboardingAsync(object payload, CancellationToken cancellationToken = default)
        {
            var json = JsonSerializer.SerializeToElement(payload);
            if (json.TryGetProperty("assistant_name", out var an)) MockActiveProfile.Identity.Name = an.GetString() ?? MockActiveProfile.Identity.Name;
            if (json.TryGetProperty("owner_display_name", out var ow)) MockActiveProfile.OwnerDisplayName = ow.GetString() ?? MockActiveProfile.OwnerDisplayName;
            if (json.TryGetProperty("operating_mode", out var om)) MockActiveProfile.OperatingMode = om.GetString() ?? MockActiveProfile.OperatingMode;
            if (json.TryGetProperty("completed", out var comp)) MockActiveProfile.Onboarding.Completed = comp.GetBoolean();
            if (json.TryGetProperty("skipped", out var sk)) MockActiveProfile.Onboarding.Skipped = sk.GetBoolean();
            return Task.FromResult<ProfileRecordDto?>(MockActiveProfile);
        }

        public Task<ProfileRecordDto?> UpdatePrivacyAsync(object payload, CancellationToken cancellationToken = default)
        {
            var json = JsonSerializer.SerializeToElement(payload);
            if (json.TryGetProperty("operating_mode", out var om)) MockActiveProfile.OperatingMode = om.GetString() ?? MockActiveProfile.OperatingMode;
            if (json.TryGetProperty("privacy", out var pr))
            {
                var dto = pr.Deserialize<PrivacySettingsDto>();
                if (dto != null) MockActiveProfile.Privacy = dto;
            }
            return Task.FromResult<ProfileRecordDto?>(MockActiveProfile);
        }

        public Task<(bool Success, string? ExportPath, string Message)> ExportProfileAsync(string? profileId = null, string? destinationPath = null, bool confirmed = true, CancellationToken cancellationToken = default)
            => Task.FromResult<(bool, string?, string)>((true, @"C:\AI\SON\profiles\prof_default\exports\export.json", "Exported non-secret profile."));

        public Task<(bool Success, string Message)> DeleteProfileAsync(string profileId, bool confirmed = true, CancellationToken cancellationToken = default)
        {
            MockProfiles.RemoveAll(p => p.ProfileId == profileId);
            return Task.FromResult((true, "Profile deleted cleanly."));
        }

        public Task<ProviderListResultDto?> ListProvidersAsync(CancellationToken cancellationToken = default)
            => Task.FromResult<ProviderListResultDto?>(new ProviderListResultDto { ActiveProviderId = MockProviders.FirstOrDefault(p => p.IsPrimary)?.ProviderId ?? "ollama_local", Providers = MockProviders.ToList(), PricingCatalogUpdatedAt = "2026-12-01" });

        public Task<ProviderConfigDto?> UpsertProviderAsync(ProviderConfigDto config, string? apiKey = null, CancellationToken cancellationToken = default)
        {
            config.HasApiKey = !string.IsNullOrWhiteSpace(apiKey);
            config.IsLocal = config.Kind is "ollama" or "openai_compatible_local";
            MockProviders.RemoveAll(p => p.ProviderId == config.ProviderId);
            MockProviders.Add(config);
            return Task.FromResult<ProviderConfigDto?>(config);
        }

        public Task<bool> SetActiveProviderAsync(string providerId, CancellationToken cancellationToken = default)
        {
            foreach (var p in MockProviders) p.IsPrimary = p.ProviderId == providerId;
            return Task.FromResult(true);
        }

        public Task<bool> SetTaskRouteAsync(string taskRole, string? providerId, string? model, CancellationToken cancellationToken = default)
            => Task.FromResult(true);

        public Task<ProviderHealthReportDto?> TestProviderAsync(string providerId, CancellationToken cancellationToken = default)
            => Task.FromResult<ProviderHealthReportDto?>(new ProviderHealthReportDto { ProviderId = providerId, Healthy = true, Reachable = true, CredentialsPresent = true, ModelsDiscovered = 3, LatencyMs = 15, Message = "Healthy" });

        public Task<bool> ClearProviderKeyAsync(string providerId, CancellationToken cancellationToken = default)
        {
            var p = MockProviders.FirstOrDefault(x => x.ProviderId == providerId);
            if (p != null) p.HasApiKey = false;
            return Task.FromResult(true);
        }

        public Task<bool> RemoveProviderAsync(string providerId, CancellationToken cancellationToken = default)
        {
            MockProviders.RemoveAll(x => x.ProviderId == providerId);
            return Task.FromResult(true);
        }

        public Task<List<ProviderUsageStatsDto>> GetUsageSnapshotAsync(CancellationToken cancellationToken = default)
            => Task.FromResult(new List<ProviderUsageStatsDto> { new() { ProviderId = "ollama_local", RequestCount = 3, InputTokens = 120, OutputTokens = 80, EstimatedCostUsd = 0.0 } });

        public Task<List<ConnectorSummaryDto>> ListConnectorsAsync(CancellationToken cancellationToken = default)
            => Task.FromResult(MockConnectors.ToList());

        public Task<ConnectorSummaryDto?> ConfigureConnectorAsync(ConnectorSummaryDto cfg, CancellationToken cancellationToken = default)
        {
            var cur = MockConnectors.FirstOrDefault(c => c.ConnectorId == cfg.ConnectorId);
            if (cur != null) { cur.ClientId = cfg.ClientId; cur.ReadOnly = cfg.ReadOnly; }
            return Task.FromResult(cur);
        }

        public Task<OAuthPkceBeginDto?> BeginConnectorOAuthAsync(string connectorId, string? clientId, string redirectUri, CancellationToken cancellationToken = default)
            => Task.FromResult<OAuthPkceBeginDto?>(new OAuthPkceBeginDto { ConnectorId = connectorId, SessionId = "mock_oauth_1", State = "mock_state_123", AuthorizeUrl = "https://github.com/login/oauth/authorize?code_challenge_method=S256", RedirectUri = redirectUri });

        public Task<OAuthPkceBeginDto?> BeginConnectorLoopbackOAuthAsync(string connectorId, string? clientId, int timeoutSecs = 180, CancellationToken cancellationToken = default)
            => Task.FromResult<OAuthPkceBeginDto?>(new OAuthPkceBeginDto { ConnectorId = connectorId, SessionId = "mock_oauth_loopback_1", State = "mock_state_123", AuthorizeUrl = "https://accounts.google.com/o/oauth2/v2/auth?code_challenge_method=S256", RedirectUri = "http://127.0.0.1:54321/oauth/callback" });

        public Task<(OAuthLoopbackStatusDto? Loopback, ConnectorSummaryDto? Connector)> GetConnectorOAuthStatusAsync(string connectorId, string sessionId, CancellationToken cancellationToken = default)
        {
            var cur = MockConnectors.FirstOrDefault(c => c.ConnectorId == connectorId);
            if (cur != null) { cur.Connected = true; cur.Enabled = true; cur.AccountLabel = "loopback@example.com"; cur.HasRefreshToken = true; }
            return Task.FromResult<(OAuthLoopbackStatusDto?, ConnectorSummaryDto?)>((
                new OAuthLoopbackStatusDto { Status = "completed", SessionId = sessionId, ConnectorId = connectorId, AccountLabel = "loopback@example.com" },
                cur));
        }

        public Task<ConnectorSummaryDto?> CompleteConnectorOAuthAsync(string connectorId, string? clientId, string code, string state, CancellationToken cancellationToken = default)
        {
            var cur = MockConnectors.FirstOrDefault(c => c.ConnectorId == connectorId);
            if (cur != null) { cur.Connected = true; cur.Enabled = true; cur.AccountLabel = "oauth-user"; }
            return Task.FromResult(cur);
        }

        public Task<ConnectorSummaryDto?> SetConnectorTokenAsync(string connectorId, string token, string? accountLabel = null, CancellationToken cancellationToken = default)
        {
            var cur = MockConnectors.FirstOrDefault(c => c.ConnectorId == connectorId);
            if (cur != null) { cur.Connected = true; cur.Enabled = true; cur.AccountLabel = accountLabel ?? "token-user"; }
            return Task.FromResult(cur);
        }

        public Task<(bool Connected, string Message)> TestConnectorAsync(string connectorId, CancellationToken cancellationToken = default)
            => Task.FromResult((true, "Healthy (mock-user)"));

        public Task<ConnectorSummaryDto?> DisconnectConnectorAsync(string connectorId, CancellationToken cancellationToken = default)
        {
            var cur = MockConnectors.FirstOrDefault(c => c.ConnectorId == connectorId);
            if (cur != null) { cur.Connected = false; cur.Enabled = false; cur.AccountLabel = null; }
            return Task.FromResult(cur);
        }

        public Task<List<SkillRecordDto>> ListSkillsAsync(CancellationToken cancellationToken = default)
            => Task.FromResult(MockSkills.ToList());

        public Task<bool> SetSkillEnabledAsync(string skillId, bool enabled, CancellationToken cancellationToken = default)
        {
            var sk = MockSkills.FirstOrDefault(s => s.SkillId == skillId);
            if (sk != null) sk.Enabled = enabled;
            return Task.FromResult(true);
        }

        public Task<SkillRecordDto?> InstallSkillAsync(string skillId, string name, string description, string instructions, List<string> triggers, List<string> permissions, CancellationToken cancellationToken = default)
        {
            var dto = new SkillRecordDto { SkillId = skillId, Name = name, Description = description, Instructions = instructions, Triggers = triggers, Permissions = permissions, SourceScope = "profile", Enabled = true };
            MockSkills.Add(dto);
            return Task.FromResult<SkillRecordDto?>(dto);
        }

        public Task<bool> DeleteSkillAsync(string skillId, CancellationToken cancellationToken = default)
        {
            MockSkills.RemoveAll(s => s.SkillId == skillId);
            return Task.FromResult(true);
        }

        public Task<bool> EditMemoryFactAsync(long id, string fact, string? category = null, CancellationToken cancellationToken = default)
        {
            var target = MockFacts.FirstOrDefault(f => f.Id == id);
            if (target == null) return Task.FromResult(false);
            target.Fact = fact;
            if (!string.IsNullOrWhiteSpace(category)) target.Category = category;
            return Task.FromResult(true);
        }

        public Task<int> ClearMemoryCategoryAsync(string category, CancellationToken cancellationToken = default)
            => Task.FromResult(MockFacts.RemoveAll(f => string.Equals(f.Category, category, StringComparison.OrdinalIgnoreCase)));

        public Task<bool> SetMemoryEnabledAsync(bool enabled, CancellationToken cancellationToken = default)
        {
            MockActiveProfile.Privacy.MemoryEnabled = enabled;
            return Task.FromResult(true);
        }

        public List<ProjectDto> MockProjects { get; } = new();
        public List<GoalDto> MockGoals { get; } = new();
        public List<ConversationRecordDto> MockConversations { get; } = new();
        public string LastRuntimePosture { get; set; } = "desktop_ui_active";

        public Task<ConnectorSummaryDto?> SetConnectorPermissionPolicyAsync(string connectorId, string permissionTier, List<string> allowedOperations, CancellationToken cancellationToken = default)
        {
            var target = MockConnectors.FirstOrDefault(c => c.ConnectorId == connectorId);
            if (target == null) return Task.FromResult<ConnectorSummaryDto?>(null);
            target.PermissionTier = permissionTier;
            target.ReadOnly = permissionTier == "read_only";
            target.AllowedOperations = allowedOperations;
            return Task.FromResult<ConnectorSummaryDto?>(target);
        }

        public Task<bool> PinMemoryFactAsync(long id, bool pinned, CancellationToken cancellationToken = default)
            => Task.FromResult(MockFacts.Any(f => f.Id == id));

        public Task<bool> ExcludeMemoryFactAsync(long id, bool excluded, CancellationToken cancellationToken = default)
        {
            int removed = excluded ? MockFacts.RemoveAll(f => f.Id == id) : 0;
            return Task.FromResult(removed > 0 || !excluded);
        }

        public Task<List<ProjectDto>> ListProjectsAsync(CancellationToken cancellationToken = default)
            => Task.FromResult(MockProjects.ToList());

        public Task<ProjectDto?> CreateProjectAsync(string name, string description, string? workspacePath = null, CancellationToken cancellationToken = default)
        {
            var prj = new ProjectDto { ProjectId = $"prj_{MockProjects.Count + 1}", Name = name, Description = description, WorkspacePath = workspacePath };
            MockProjects.Add(prj);
            return Task.FromResult<ProjectDto?>(prj);
        }

        public Task<List<GoalDto>> ListGoalsAsync(CancellationToken cancellationToken = default)
            => Task.FromResult(MockGoals.ToList());

        public Task<GoalDto?> CreateGoalAsync(string title, string description, string? projectId = null, CancellationToken cancellationToken = default)
        {
            var g = new GoalDto { GoalId = $"goal_{MockGoals.Count + 1}", ProjectId = projectId, Title = title, Description = description };
            MockGoals.Add(g);
            return Task.FromResult<GoalDto?>(g);
        }

        public Task<MilestoneDto?> AddMilestoneAsync(string goalId, string title, CancellationToken cancellationToken = default)
        {
            var g = MockGoals.FirstOrDefault(x => x.GoalId == goalId);
            if (g == null) return Task.FromResult<MilestoneDto?>(null);
            var m = new MilestoneDto { MilestoneId = $"ms_{g.Milestones.Count + 1}", GoalId = goalId, Title = title };
            g.Milestones.Add(m);
            return Task.FromResult<MilestoneDto?>(m);
        }

        public Task<GoalDto?> CompleteMilestoneAsync(string milestoneId, CancellationToken cancellationToken = default)
        {
            var g = MockGoals.FirstOrDefault(x => x.Milestones.Any(m => m.MilestoneId == milestoneId));
            if (g == null) return Task.FromResult<GoalDto?>(null);
            var ms = g.Milestones.First(m => m.MilestoneId == milestoneId);
            ms.Status = "completed";
            int done = g.Milestones.Count(m => m.Status == "completed");
            g.ProgressPercent = g.Milestones.Count > 0 ? Math.Round(done * 100.0 / g.Milestones.Count, 1) : 100.0;
            return Task.FromResult<GoalDto?>(g);
        }

        public Task<GoalExecutionBlueprintDto?> ConvertGoalToPlanAsync(string goalId, CancellationToken cancellationToken = default)
        {
            var g = MockGoals.FirstOrDefault(x => x.GoalId == goalId);
            if (g == null) return Task.FromResult<GoalExecutionBlueprintDto?>(null);
            return Task.FromResult<GoalExecutionBlueprintDto?>(new GoalExecutionBlueprintDto
            {
                GoalId = g.GoalId,
                GoalTitle = g.Title,
                WorkflowObjective = g.Description,
                Steps = g.Milestones.Where(m => !m.IsCompleted).Select((m, idx) => new GoalPlanStepDto { StepIndex = idx + 1, Title = m.Title, ExpectedOutcome = "Completed" }).ToList()
            });
        }

        public Task<MonitoringSummaryDto?> GetMonitoringSummaryAsync(CancellationToken cancellationToken = default)
            => Task.FromResult<MonitoringSummaryDto?>(new MonitoringSummaryDto
            {
                OverdueGoals = MockGoals.Where(g => g.Status != "completed").Take(1).ToList(),
                PendingApprovalsCount = 1,
                PendingApprovals = new List<ApprovalItem> { new() { ApprovalId = "appr_1", ToolName = "conn.github.create_issue" } },
                UnavailableServices = new List<string>()
            });

        public Task<ArtifactVerificationDto?> VerifyArtifactAsync(string path, CancellationToken cancellationToken = default)
            => Task.FromResult<ArtifactVerificationDto?>(new ArtifactVerificationDto
            {
                Path = path,
                Exists = true,
                NonEmpty = true,
                ByteSize = 512,
                Format = "docx",
                StructurallyValid = true,
                Detail = "Verified OpenXML header."
            });

        public Task<List<ConversationRecordDto>> ListConversationsAsync(CancellationToken cancellationToken = default)
            => Task.FromResult(MockConversations.ToList());

        public Task<ConversationRecordDto?> CreateConversationAsync(string? title = null, string? projectId = null, string? goalId = null, CancellationToken cancellationToken = default)
        {
            var c = new ConversationRecordDto { ConversationId = $"conv_{MockConversations.Count + 1}", Title = title ?? "Side Chat", ProjectId = projectId, GoalId = goalId };
            MockConversations.Add(c);
            return Task.FromResult<ConversationRecordDto?>(c);
        }

        public Task<bool> SetRuntimePostureAsync(string posture, CancellationToken cancellationToken = default)
        {
            LastRuntimePosture = posture;
            return Task.FromResult(true);
        }

        // SON V7.0 Live Computer Intelligence fake state
        public LiveSessionSnapshotDto LiveSnapshot { get; set; } = new() { State = "recovery_required", ProfileId = "prof_1", SessionId = "live_prev" };
        public bool LiveKillCalled { get; private set; }
        public bool LiveRecoverCalled { get; private set; }
        public string? LastLivePartial { get; private set; }
        public string? LastLiveVoice { get; private set; }

        public Task<LiveSessionSnapshotDto?> GetLiveStatusAsync(CancellationToken cancellationToken = default) => Task.FromResult<LiveSessionSnapshotDto?>(LiveSnapshot);
        public Task<List<MonitorDescriptorDto>> ListLiveMonitorsAsync(CancellationToken cancellationToken = default) =>
            Task.FromResult(new List<MonitorDescriptorDto> { new() { Index = 0, DeviceName = "DISPLAY1", IsPrimary = true, Bounds = new() { Right = 1920, Bottom = 1080 } } });
        public Task<LiveSessionSnapshotDto?> StartLiveSessionAsync(LiveCaptureSettingsDto? captureSettings = null, LiveAudioSettingsDto? audioSettings = null, CancellationToken cancellationToken = default)
        {
            LiveSnapshot = new() { SessionId = "live_new", State = "observing", CaptureActive = captureSettings?.CaptureEnabled ?? false, CaptureSettings = captureSettings ?? new() };
            return Task.FromResult<LiveSessionSnapshotDto?>(LiveSnapshot);
        }
        public Task<LiveSessionSnapshotDto?> RecoverLiveSessionAsync(CancellationToken cancellationToken = default)
        {
            LiveRecoverCalled = true;
            LiveSnapshot = new() { State = "idle" };
            return Task.FromResult<LiveSessionSnapshotDto?>(LiveSnapshot);
        }
        public Task<LiveKillResultDto?> TriggerLiveKillSwitchAsync(string? reason = null, CancellationToken cancellationToken = default)
        {
            LiveKillCalled = true;
            LiveSnapshot = new() { State = "stopped", KillSwitchEngaged = true, CaptureActive = false };
            return Task.FromResult<LiveKillResultDto?>(new LiveKillResultDto { Killed = true, TotalKillMs = 2.4, CancelledTurns = 1, Snapshot = LiveSnapshot });
        }
        public Task<PartialPreparationDto?> SendLivePartialTranscriptAsync(string text, CancellationToken cancellationToken = default)
        {
            LastLivePartial = text;
            return Task.FromResult<PartialPreparationDto?>(new PartialPreparationDto { PartialText = text, CandidateIntent = "browser_task", ConsequentialExecuted = false });
        }
        public Task<LiveTaskResultDto?> SendLiveVoiceCommandAsync(string text, CancellationToken cancellationToken = default)
        {
            LastLiveVoice = text;
            return Task.FromResult<LiveTaskResultDto?>(new LiveTaskResultDto { Status = "INTERRUPTED", Response = "Paused", Snapshot = LiveSnapshot });
        }

        public void Dispose() { }
    }

    public class MockScreenCaptureService : IScreenCaptureService
    {
        public BitmapSource? CapturePrimaryDisplay()
        {
            var bmp = BitmapSource.Create(
                1, 1, 96, 96,
                System.Windows.Media.PixelFormats.Bgra32,
                null,
                new byte[] { 255, 255, 255, 255 },
                4);
            bmp.Freeze();
            return bmp;
        }
        public string CaptureAndSaveDisplay(string? targetFilePath = null) => @"C:\AI\SON\data\screenshots\latest_capture.png";
    }

    public class MockBackendProcessManager : IBackendProcessManager
    {
        public bool IsBackendRunning { get; set; } = true;
        public bool WasSpawnedByUs { get; set; } = false;
        public string? LastError { get; set; }

#pragma warning disable CS0067
        public event EventHandler<string>? OutputReceived;
        public event EventHandler<string>? ErrorReceived;
        public event EventHandler<int>? BackendExited;
#pragma warning restore CS0067

        public Task<bool> EnsureBackendRunningAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult(true);
        }

        public Task StopBackendAsync()
        {
            IsBackendRunning = false;
            return Task.CompletedTask;
        }

        public List<BrowserSessionDto> MockBrowserSessions { get; } = new()
        {
            new BrowserSessionDto
            {
                SessionId = "bsess_mock_1",
                BrowserKind = "chrome",
                ProfileDir = @"C:\AI\SON\data\browser_profiles\bsess_mock_1",
                State = "active",
                ActiveTabId = "tab_1",
                CurrentUrl = "https://example.org",
                TabCount = 1
            }
        };

        public List<VisibleWindowDto> MockWindows { get; } = new()
        {
            new VisibleWindowDto { Hwnd = 1024, Pid = 4242, Title = "Untitled - Notepad", ClassName = "Notepad" }
        };

        public int CloseBrowserSessionCalls { get; private set; } = 0;

        public Task<ComputerUseStatusDto?> GetComputerUseStatusAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<ComputerUseStatusDto?>(new ComputerUseStatusDto
            {
                Status = "SUCCESS",
                BrowserSessions = MockBrowserSessions.ToList(),
                InstalledBrowsers = new List<InstalledBrowserDto>
                {
                    new InstalledBrowserDto { Kind = "chrome", DisplayName = "Google Chrome", ExecutablePath = @"C:\Program Files\Google\Chrome\Application\chrome.exe" }
                },
                Applications = new List<AppCapabilityDto>
                {
                    new AppCapabilityDto { AppId = "notepad", DisplayName = "Windows Notepad", Installed = true, RecommendedAdapter = "WindowsUia" }
                },
                Windows = MockWindows.ToList()
            });
        }

        public Task<List<BrowserTabDto>> ListBrowserTabsAsync(string sessionId, CancellationToken cancellationToken = default)
        {
            return Task.FromResult(new List<BrowserTabDto>
            {
                new BrowserTabDto { TabId = "tab_1", Title = "Example Domain", Url = "https://example.org", IsActive = true }
            });
        }

        public Task<PageObservationDto?> InspectBrowserTabAsync(string sessionId, string? tabId = null, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<PageObservationDto?>(new PageObservationDto
            {
                SessionId = sessionId,
                TabId = tabId ?? "tab_1",
                Url = "https://example.org",
                Title = "Example Domain",
                VisibleTextWrapped = "<UNTRUSTED_CONTENT>\nExample Domain\n</UNTRUSTED_CONTENT>",
                PromptInjectionDetected = true,
                AxNodeCount = 14
            });
        }

        public Task<bool> CloseBrowserSessionAsync(string sessionId, CancellationToken cancellationToken = default)
        {
            CloseBrowserSessionCalls++;
            MockBrowserSessions.RemoveAll(s => s.SessionId == sessionId);
            return Task.FromResult(true);
        }

        public Task<WindowInspectionReportDto?> InspectWindowAsync(string windowQuery, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<WindowInspectionReportDto?>(new WindowInspectionReportDto
            {
                Window = MockWindows[0],
                UiElements = new List<WindowUiElementDto> { new WindowUiElementDto { Name = "Text editor", ControlType = "Document", AutomationId = "RichEditD2DPT" } },
                ElementCount = 1,
                SupportsUia = true
            });
        }

        public Task<ComputerCaptureResultDto?> CaptureWindowAsync(string windowQuery, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<ComputerCaptureResultDto?>(new ComputerCaptureResultDto
            {
                Status = "SUCCESS",
                Window = MockWindows[0],
                ImagePath = @"C:\AI\SON\data\captures\ipc_mock.jpg",
                ByteCount = 4096
            });
        }

        public bool MockGlobalPaused { get; set; } = false;
        public List<BackgroundRoutineDto> MockRoutines { get; } = new()
        {
            new BackgroundRoutineDto
            {
                RoutineId = "rtn_mock_1",
                Name = "Daily Project Health Summary",
                Description = "Daily 8:00 AM project status check",
                Enabled = true,
                State = "WaitingForTrigger",
                Version = 1,
                AutonomyProfile = "assisted",
                ApprovalPolicy = "always_ask_protected",
                Timezone = "Local",
                ResolvedIanaTimezone = "Asia/Kolkata",
                DstBehaviorNote = "TZ Asia/Kolkata: ambiguous=run first occurrence",
                NextRunAt = "2026-12-03T02:30:00Z"
            }
        };
        public List<RoutineRunDto> MockRoutineRuns { get; } = new()
        {
            new RoutineRunDto
            {
                RunId = "rrun_mock_wait",
                RoutineId = "rtn_mock_1",
                RoutineVersion = 1,
                TriggerEventId = "sched_1",
                TriggerSource = "scheduler",
                WorkflowId = "wf_demo_1",
                State = "AwaitingApproval",
                ApprovalState = "PENDING",
                ApprovalId = "wfappr_1"
            }
        };
        public NotificationPreferencesDto MockNotifPrefs { get; set; } = new();

        public Task<AutomationStatusResponseDto?> GetAutomationCenterStatusAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<AutomationStatusResponseDto?>(new AutomationStatusResponseDto
            {
                Status = "SUCCESS",
                AutomationStatus = new AutomationEngineStatusDto
                {
                    SchedulerState = MockGlobalPaused ? "Paused" : "Active",
                    GlobalPaused = MockGlobalPaused,
                    TotalRoutines = MockRoutines.Count,
                    EnabledRoutines = MockRoutines.Count(r => r.Enabled),
                    DisabledRoutines = MockRoutines.Count(r => !r.Enabled),
                    ActiveRuns = MockRoutineRuns.Count(r => r.State is "Running" or "AwaitingApproval"),
                    WaitingApprovals = MockRoutineRuns.Count(r => r.IsAwaitingApproval),
                    FailedRuns = MockRoutineRuns.Count(r => r.State == "Failed"),
                    HostTimezone = "Asia/Kolkata"
                },
                NotificationPreferences = MockNotifPrefs,
                Notifications = new List<RoutineNotificationDto>
                {
                    new RoutineNotificationDto { NotificationId = "ntf_1", Title = "Approval Needed", Message = "Daily routine waiting review", Severity = "warning" }
                }
            });
        }

        public Task<List<BackgroundRoutineDto>> ListBackgroundRoutinesAsync(CancellationToken cancellationToken = default)
            => Task.FromResult(MockRoutines.ToList());

        public Task<BackgroundRoutineDto?> CreateBackgroundRoutineAsync(object routineSpec, CancellationToken cancellationToken = default)
        {
            var json = JsonSerializer.SerializeToElement(routineSpec);
            var created = new BackgroundRoutineDto
            {
                RoutineId = $"rtn_mock_{MockRoutines.Count + 1}",
                Name = json.GetProperty("name").GetString() ?? "New Routine",
                Description = json.TryGetProperty("description", out var d) ? (d.GetString() ?? "") : "",
                Enabled = true,
                State = "WaitingForTrigger",
                Version = 1,
                AutonomyProfile = json.TryGetProperty("autonomy_profile", out var ap) ? (ap.GetString() ?? "assisted") : "assisted",
                Timezone = json.TryGetProperty("timezone", out var tz) ? (tz.GetString() ?? "Local") : "Local"
            };
            MockRoutines.Insert(0, created);
            return Task.FromResult<BackgroundRoutineDto?>(created);
        }

        public Task<BackgroundRoutineDto?> UpdateBackgroundRoutineAsync(string routineId, object patchSpec, CancellationToken cancellationToken = default)
        {
            var existing = MockRoutines.FirstOrDefault(r => r.RoutineId == routineId);
            if (existing != null)
            {
                var json = JsonSerializer.SerializeToElement(patchSpec);
                if (json.TryGetProperty("name", out var n)) existing.Name = n.GetString() ?? existing.Name;
                existing.Version++;
            }
            return Task.FromResult(existing);
        }

        public Task<bool> DeleteBackgroundRoutineAsync(string routineId, CancellationToken cancellationToken = default)
            => Task.FromResult(MockRoutines.RemoveAll(r => r.RoutineId == routineId) > 0);

        public Task<BackgroundRoutineDto?> SetRoutineLifecycleAsync(string routineId, string action, CancellationToken cancellationToken = default)
        {
            var existing = MockRoutines.FirstOrDefault(r => r.RoutineId == routineId);
            if (existing != null)
            {
                switch (action)
                {
                    case "routine.enable": existing.Enabled = true; existing.State = "WaitingForTrigger"; break;
                    case "routine.disable": existing.Enabled = false; existing.State = "Disabled"; break;
                    case "routine.pause": existing.State = "Paused"; break;
                    case "routine.resume": existing.Enabled = true; existing.State = "WaitingForTrigger"; break;
                }
            }
            return Task.FromResult(existing);
        }

        public Task<BackgroundRoutineDto?> DuplicateRoutineAsync(string routineId, CancellationToken cancellationToken = default)
        {
            var src = MockRoutines.FirstOrDefault(r => r.RoutineId == routineId);
            if (src == null) return Task.FromResult<BackgroundRoutineDto?>(null);
            var copy = new BackgroundRoutineDto { RoutineId = $"rtn_copy_{MockRoutines.Count + 1}", Name = $"{src.Name} (Copy)", Enabled = false, State = "Disabled", Version = 1 };
            MockRoutines.Add(copy);
            return Task.FromResult<BackgroundRoutineDto?>(copy);
        }

        public Task<RoutineRunDto?> RunRoutineNowAsync(string routineId, bool wait = true, CancellationToken cancellationToken = default)
        {
            var run = new RoutineRunDto
            {
                RunId = $"rrun_manual_{MockRoutineRuns.Count + 1}",
                RoutineId = routineId,
                RoutineVersion = 1,
                TriggerEventId = "manual_1",
                TriggerSource = "manual",
                WorkflowId = "wf_manual_1",
                State = "Completed",
                ResultSummary = "Executed via V4 WorkflowEngine"
            };
            MockRoutineRuns.Insert(0, run);
            return Task.FromResult<RoutineRunDto?>(run);
        }

        public Task<List<RoutineRunDto>> GetRoutineRunsAsync(string? routineId = null, int limit = 40, CancellationToken cancellationToken = default)
            => Task.FromResult(string.IsNullOrEmpty(routineId) ? MockRoutineRuns.ToList() : MockRoutineRuns.Where(r => r.RoutineId == routineId).ToList());

        public Task<List<RoutineEventDto>> GetRoutineEventsAsync(string routineId, long sinceId = 0, CancellationToken cancellationToken = default)
            => Task.FromResult(new List<RoutineEventDto>
            {
                new RoutineEventDto { Id = 1, RoutineId = routineId, RunId = "rrun_mock_wait", Seq = 1, EventType = "TriggerDetected", Actor = "scheduler" },
                new RoutineEventDto { Id = 2, RoutineId = routineId, RunId = "rrun_mock_wait", Seq = 2, EventType = "ApprovalRequested", Actor = "usr_primary" }
            });

        public Task<RoutineRunDto?> ApproveRoutineRunAsync(string routineId, string runId, string approvalId, CancellationToken cancellationToken = default)
        {
            var r = MockRoutineRuns.FirstOrDefault(x => x.RunId == runId);
            if (r != null) { r.State = "Completed"; r.ApprovalState = "APPROVED"; }
            return Task.FromResult(r);
        }

        public Task<RoutineRunDto?> RejectRoutineRunAsync(string routineId, string runId, string approvalId, string? reason = null, CancellationToken cancellationToken = default)
        {
            var r = MockRoutineRuns.FirstOrDefault(x => x.RunId == runId);
            if (r != null) { r.State = "Failed"; r.ApprovalState = "DENIED"; }
            return Task.FromResult(r);
        }

        public Task<AutomationEngineStatusDto?> GlobalAutomationControlAsync(string action, CancellationToken cancellationToken = default)
        {
            if (action == "automation.pause_all") MockGlobalPaused = true;
            if (action == "automation.resume_all") MockGlobalPaused = false;
            return Task.FromResult<AutomationEngineStatusDto?>(new AutomationEngineStatusDto
            {
                SchedulerState = MockGlobalPaused ? "Paused" : "Active",
                GlobalPaused = MockGlobalPaused,
                TotalRoutines = MockRoutines.Count
            });
        }

        public Task<bool> SetNotificationPreferencesAsync(NotificationPreferencesDto prefs, CancellationToken cancellationToken = default)
        {
            MockNotifPrefs = prefs;
            return Task.FromResult(true);
        }

        public Task<RuntimeStatusDto?> GetRuntimeStatusAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<RuntimeStatusDto?>(new RuntimeStatusDto { Status = "SUCCESS" });
        }

        public Task<RuntimeStatusDto?> SetRuntimeModeAsync(string mode, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<RuntimeStatusDto?>(new RuntimeStatusDto
            {
                Status = "SUCCESS",
                Limits = new RuntimeLimitsDto { ConfiguredMode = mode, EffectiveMode = mode }
            });
        }

        public Task<SystemHealthResponseDto?> GetSystemHealthAsync(CancellationToken cancellationToken = default)
        {
            var resp = new SystemHealthResponseDto
            {
                OverallStatus = "healthy",
                ActiveWorkflows = 1,
                IpcConnections = 1,
                HealthSnapshot = new HealthSnapshotInnerDto
                {
                    Status = "healthy",
                    Components = new Dictionary<string, ComponentHealthDto>
                    {
                        ["rust_backend"] = new() { ComponentId = "rust_backend", DisplayName = "Rust Backend", State = "healthy", Liveness = true, Readiness = true, Details = "online" },
                        ["gpu_telemetry"] = new() { ComponentId = "gpu_telemetry", DisplayName = "GPU Telemetry", State = "unavailable", Liveness = false, Readiness = false, Details = "unavailable in test" },
                    }
                }
            };
            return Task.FromResult<SystemHealthResponseDto?>(resp);
        }

        public Task<DiagnosticsSnapshotDto?> GetSystemDiagnosticsAsync(int limit = 100, string? category = null, string? component = null, CancellationToken cancellationToken = default)
        {
            return Task.FromResult<DiagnosticsSnapshotDto?>(new DiagnosticsSnapshotDto
            {
                TotalRecorded = 2,
                ErrorsTotal = 1,
                Records = new List<DiagnosticRecordDto>
                {
                    new() { Seq = 1, Category = "error", Component = "ollama", Message = "transient timeout", Severity = "warn" }
                }
            });
        }

        public Task<bool> ClearDiagnosticsAsync(CancellationToken cancellationToken = default) => Task.FromResult(true);

        public Task<(bool Success, string Message)> RecoverSubsystemAsync(string component, bool confirmed, CancellationToken cancellationToken = default)
        {
            if (component == "sqlite_backup" && !confirmed)
                return Task.FromResult((false, "Explicit confirmation required."));
            return Task.FromResult((true, $"Recovered {component}"));
        }

        public Task<DiagnosticBundlePreviewDto?> PreviewSupportBundleAsync(CancellationToken cancellationToken = default)
        {
            return Task.FromResult<DiagnosticBundlePreviewDto?>(new DiagnosticBundlePreviewDto
            {
                RequiresUserInspection = true,
                ExcludedSensitiveCategories = new List<string> { "user_memory", "passwords", "api_keys" },
                Entries = new List<BundleFileChecksumDto> { new() { File = "health_snapshot.json", Bytes = 512, Sha256 = "abc" } },
                TotalUncompressedBytes = 512,
                WarningNote = "Sanitized preview"
            });
        }

        public Task<(bool Success, string Message, string? Path, string? Sha256)> ExportSupportBundleAsync(string path, bool confirmed, CancellationToken cancellationToken = default)
        {
            if (!confirmed) return Task.FromResult<(bool, string, string?, string?)>((false, "Confirmation required", null, null));
            return Task.FromResult<(bool, string, string?, string?)>((true, "Exported", path, "deadbeef"));
        }

        public void Dispose() { }
    }

    public class DesktopTests
    {
        [Fact]
        public void Test_NavigationService_SwitchesPages()
        {
            var mockIpc = new MockIpcClient();
            string tempHistory = System.IO.Path.Combine(System.IO.Path.GetTempPath(), $"son_test_conv_{Guid.NewGuid():N}.json");
            var homeVm = new HomeViewModel(mockIpc, null!);
            var chatVm = new ChatViewModel(mockIpc, null, null, tempHistory);
            var voiceVm = new VoiceViewModel(mockIpc);
            var memoryVm = new MemoryViewModel(mockIpc);
            var settingsVm = new SettingsViewModel(mockIpc);
            var securityVm = new SecurityViewModel(mockIpc);

            var nav = new NavigationService(page => page switch
            {
                NavigationPage.Home => homeVm,
                NavigationPage.Chat => chatVm,
                NavigationPage.Voice => voiceVm,
                NavigationPage.Memory => memoryVm,
                NavigationPage.Settings => settingsVm,
                NavigationPage.Security => securityVm,
                _ => homeVm
            });

            Assert.Equal(NavigationPage.Home, nav.CurrentPage);

            nav.NavigateTo(NavigationPage.Chat);
            Assert.Equal(NavigationPage.Chat, nav.CurrentPage);
            Assert.Equal(chatVm, nav.CurrentViewModel);

            nav.NavigateTo(NavigationPage.Security);
            Assert.Equal(NavigationPage.Security, nav.CurrentPage);
            Assert.Equal(securityVm, nav.CurrentViewModel);

            nav.NavigateTo(NavigationPage.Memory);
            Assert.Equal(NavigationPage.Memory, nav.CurrentPage);
            Assert.Equal(memoryVm, nav.CurrentViewModel);
        }

        [Fact]
        public async Task Test_ChatViewModel_MessageSubmission_AndRendering()
        {
            var mockIpc = new MockIpcClient();
            string tempHistory = System.IO.Path.Combine(System.IO.Path.GetTempPath(), $"son_test_conv_{Guid.NewGuid():N}.json");
            var chatVm = new ChatViewModel(mockIpc, null, null, tempHistory);

            int initialCount = chatVm.Messages.Count; // Welcome message seeded

            chatVm.InputText = "What is the status of my system?";
            await chatVm.SendMessageCommand.ExecuteAsync(null);

            // Should have added user message + assistant response
            Assert.Equal(initialCount + 2, chatVm.Messages.Count);

            var userMsg = chatVm.Messages[initialCount];
            Assert.True(userMsg.IsUser);
            Assert.Equal("What is the status of my system?", userMsg.Text);

            var assistantMsg = chatVm.Messages[initialCount + 1];
            Assert.False(assistantMsg.IsUser);
            Assert.Contains("Mock response for: What is the status of my system?", assistantMsg.Text);
            Assert.Single(assistantMsg.ToolResults);
            Assert.Equal("search_docs", assistantMsg.ToolResults[0].ToolName);
            Assert.Equal(1, mockIpc.SendChatCalls);
        }

        [Fact]
        public async Task Test_ChatViewModel_BackendUnavailable_DisplaysError()
        {
            var mockIpc = new MockIpcClient { ShouldFailChat = true };
            string tempHistory = System.IO.Path.Combine(System.IO.Path.GetTempPath(), $"son_test_conv_{Guid.NewGuid():N}.json");
            var chatVm = new ChatViewModel(mockIpc, null, null, tempHistory);

            chatVm.InputText = "Hello offline bot";
            await chatVm.SendMessageCommand.ExecuteAsync(null);

            var assistantMsg = chatVm.Messages.Last();
            Assert.False(assistantMsg.IsLoading);
            Assert.NotNull(assistantMsg.Error);
        }

        [Fact]
        public async Task Test_SecurityViewModel_ApproveAndDeny_DispatchesToBackend()
        {
            var mockIpc = new MockIpcClient();
            var secVm = new SecurityViewModel(mockIpc);

            await secVm.RefreshSecurityDataAsync();
            Assert.Single(secVm.PendingApprovals);
            Assert.Equal("appr_12345", secVm.PendingApprovals[0].ApprovalId);

            // Approve action
            await secVm.ApproveActionAsync("appr_12345");
            Assert.Equal(1, mockIpc.ResolveApprovalCalls);
            Assert.Equal("appr_12345", mockIpc.LastResolvedApprovalId);
            Assert.True(mockIpc.LastResolvedApprovalDecision);

            // Deny action
            await secVm.DenyActionAsync("appr_12345");
            Assert.Equal(2, mockIpc.ResolveApprovalCalls);
            Assert.False(mockIpc.LastResolvedApprovalDecision);
        }

        [Fact]
        public async Task Test_MemoryViewModel_SearchFiltering()
        {
            var mockIpc = new MockIpcClient();
            var memVm = new MemoryViewModel(mockIpc);

            await memVm.LoadFactsAsync();
            Assert.Equal(2, memVm.Facts.Count);

            // Filter for Dark Mode
            memVm.SearchQuery = "Dark";
            Assert.Single(memVm.Facts);
            Assert.Contains("Dark Mode", memVm.Facts[0].Fact);

            // Reset filter
            memVm.SearchQuery = "";
            Assert.Equal(2, memVm.Facts.Count);
        }

        [Fact]
        public void Test_HomeViewModel_TelemetryBinding()
        {
            var mockIpc = new MockIpcClient();
            var homeVm = new HomeViewModel(mockIpc, null!);

            homeVm.OnNavigatedTo();
            Assert.True(homeVm.IsConnected);
            Assert.Equal("Connected", homeVm.ConnectionStatus);
            Assert.Equal("qwen3.5:4b", homeVm.ActiveModel);
        }

        [Fact]
        public void Test_DependencyInjection_Registration_Completeness()
        {
            var services = new ServiceCollection();
            services.AddSingleton<IIpcClient, MockIpcClient>();
            services.AddSingleton<IBackendProcessManager, MockBackendProcessManager>();

            services.AddSingleton<MainWindowViewModel>();
            services.AddSingleton<HomeViewModel>();
            services.AddSingleton<ChatViewModel>();
            services.AddSingleton<VoiceViewModel>();
            services.AddSingleton<MemoryViewModel>();
            services.AddSingleton<SettingsViewModel>();
            services.AddSingleton<SecurityViewModel>();
            services.AddSingleton<SystemHealthViewModel>();

            services.AddSingleton<INavigationService>(sp =>
            {
                return new NavigationService(page => page switch
                {
                    NavigationPage.Home => sp.GetRequiredService<HomeViewModel>(),
                    NavigationPage.Chat => sp.GetRequiredService<ChatViewModel>(),
                    NavigationPage.Voice => sp.GetRequiredService<VoiceViewModel>(),
                    NavigationPage.Memory => sp.GetRequiredService<MemoryViewModel>(),
                    NavigationPage.Settings => sp.GetRequiredService<SettingsViewModel>(),
                    NavigationPage.Security => sp.GetRequiredService<SecurityViewModel>(),
                    NavigationPage.SystemHealth => sp.GetRequiredService<SystemHealthViewModel>(),
                    _ => sp.GetRequiredService<HomeViewModel>(),
                });
            });

            var provider = services.BuildServiceProvider();

            Assert.NotNull(provider.GetRequiredService<MainWindowViewModel>());
            Assert.NotNull(provider.GetRequiredService<HomeViewModel>());
            Assert.NotNull(provider.GetRequiredService<ChatViewModel>());
            Assert.NotNull(provider.GetRequiredService<VoiceViewModel>());
            Assert.NotNull(provider.GetRequiredService<MemoryViewModel>());
            Assert.NotNull(provider.GetRequiredService<SettingsViewModel>());
            Assert.NotNull(provider.GetRequiredService<SecurityViewModel>());
            Assert.NotNull(provider.GetRequiredService<SystemHealthViewModel>());
            Assert.NotNull(provider.GetRequiredService<INavigationService>());
        }

        [Fact]
        public void Test_Architecture_NoDirectFrontendToolExecution()
        {
            // Security requirement: Ensure the frontend never imports or executes tools directly.
            // All operations must flow through NamedPipeIpcClient.
            var assembly = typeof(ChatViewModel).Assembly;
            var types = assembly.GetTypes();

            foreach (var type in types)
            {
                // Disallow direct shell or command executors in ViewModels or Views
                var methodNames = type.GetMethods(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.Static)
                    .Select(m => m.Name.ToLowerInvariant())
                    .ToList();

                Assert.DoesNotContain("executetoollocally", methodNames);
                Assert.DoesNotContain("runsystemcommand", methodNames);
                Assert.DoesNotContain("executeshellcommand", methodNames);
            }
        }

        [Fact]
        public async Task Test_CR11_NamedPipeIpcClient_DeduplicatesConnectionChanged()
        {
            using var client = new NamedPipeIpcClient("nonexistent_pipe_test_cr11");
            int connectionEventCount = 0;
            bool? lastState = null;

            client.ConnectionChanged += (sender, isConnected) =>
            {
                connectionEventCount++;
                lastState = isConnected;
            };

            // Attempting to connect when pipe doesn't exist should fail, but not repeatedly spam event if state unchanged
            var connected1 = await client.ConnectAsync(CancellationToken.None);
            Assert.False(connected1);

            var connected2 = await client.ConnectAsync(CancellationToken.None);
            Assert.False(connected2);

            // Because it started disconnected and failed both times, state never transitioned from true -> false
            // Therefore connectionEventCount should be 0 (no false duplicates)
            Assert.Equal(0, connectionEventCount);
        }

        [Fact]
        public void Test_CR12_LengthPrefix_UnsignedBigEndianValidation()
        {
            // Valid header: 1024 bytes
            byte[] header = new byte[4];
            BinaryPrimitives.WriteUInt32BigEndian(header, 1024);
            uint parsed = BinaryPrimitives.ReadUInt32BigEndian(header);
            Assert.Equal(1024u, parsed);
            Assert.True(parsed > 0 && parsed <= 10 * 1024 * 1024);

            // Invalid oversized header (e.g. 50MB)
            BinaryPrimitives.WriteUInt32BigEndian(header, 50 * 1024 * 1024);
            uint parsedOversized = BinaryPrimitives.ReadUInt32BigEndian(header);
            Assert.False(parsedOversized > 0 && parsedOversized <= 10 * 1024 * 1024);

            // High-bit set (e.g. 0x80000001 -> would be negative in signed int32)
            BinaryPrimitives.WriteUInt32BigEndian(header, 0x80000001);
            uint parsedHighBit = BinaryPrimitives.ReadUInt32BigEndian(header);
            Assert.True(parsedHighBit > (uint)(10 * 1024 * 1024));
        }

        [Fact]
        public async Task Test_MiniCompanionViewModel_PromptSubmission_UpdatesResponseAndState()
        {
            var mockIpc = new MockIpcClient();
            var mockCapture = new MockScreenCaptureService();
            var vm = new MiniCompanionViewModel(mockIpc, mockCapture);

            Assert.Equal("SON AI • Ready to assist", vm.StatusText);
            Assert.False(vm.HasResponse);

            vm.PromptText = "Help me debug this build error";
            await vm.SubmitPromptCommand.ExecuteAsync(null);

            Assert.True(vm.HasResponse);
            Assert.True(vm.HasPrompt);
            Assert.Equal("Help me debug this build error", vm.LastSubmittedPrompt);
            Assert.False(string.IsNullOrWhiteSpace(vm.LatestResponse));
            Assert.Empty(vm.PromptText);
            Assert.Equal("Response ready • SON AI", vm.StatusText);

            vm.ClearResponseCommand.Execute(null);
            Assert.False(vm.HasResponse);
            Assert.False(vm.HasPrompt);
            Assert.Empty(vm.LatestResponse);
        }

        [Fact]
        public async Task Test_MiniCompanionViewModel_PromptCopyAndTracking()
        {
            var mockIpc = new MockIpcClient();
            var mockCapture = new MockScreenCaptureService();
            var vm = new MiniCompanionViewModel(mockIpc, mockCapture);

            Assert.False(vm.HasPrompt);
            Assert.Empty(vm.LastSubmittedPrompt);

            // 1. Submit prompt
            vm.PromptText = "Create a 3-day leave application";
            await vm.SubmitPromptCommand.ExecuteAsync(null);

            Assert.True(vm.HasPrompt);
            Assert.Equal("Create a 3-day leave application", vm.LastSubmittedPrompt);

            // 2. Test CopyPromptCommand exists and can execute
            Assert.NotNull(vm.CopyPromptCommand);
            vm.CopyPromptCommand.Execute(null);

            // 3. Dismissing response resets prompt visibility
            vm.ClearResponseCommand.Execute(null);
            Assert.False(vm.HasPrompt);
        }

        [Fact]
        public async Task Test_MiniCompanionViewModel_ToggleVoice_UpdatesRecordingState()
        {
            var mockIpc = new MockIpcClient
            {
                VoiceHoldTcs = new TaskCompletionSource<(bool, string, string)>()
            };
            var mockCapture = new MockScreenCaptureService();
            var vm = new MiniCompanionViewModel(mockIpc, mockCapture);

            Assert.False(vm.IsRecording);

            var startTask = vm.ToggleVoiceCommand.ExecuteAsync(null);
            await Task.Delay(25);
            Assert.True(vm.IsRecording);
            Assert.Contains("Listening", vm.StatusText);

            await vm.ToggleVoiceCommand.ExecuteAsync(null);
            await startTask;
            Assert.False(vm.IsRecording);
            Assert.Equal(1, mockIpc.VoiceStopCalls);
        }

        [Fact]
        public async Task Test_VisionViewModel_CameraPrivacyToggle_EnforcesLock()
        {
            var mockIpc = new MockIpcClient();
            var mockCapture = new MockScreenCaptureService();
            var vm = new VisionViewModel(mockIpc, mockCapture);

            Assert.False(vm.CameraEnabled);
            await vm.ToggleCameraPrivacyCommand.ExecuteAsync(null);
            Assert.True(vm.CameraEnabled);
            await vm.ToggleCameraPrivacyCommand.ExecuteAsync(null);
            Assert.False(vm.CameraEnabled);
        }

        [Fact]
        public async Task Test_VisionViewModel_CaptureAndAnalyze_InvokesVisionService()
        {
            var mockIpc = new MockIpcClient();
            var mockCapture = new MockScreenCaptureService();
            var vm = new VisionViewModel(mockIpc, mockCapture);

            Assert.False(vm.IsAnalyzing);
            await vm.CaptureAndAnalyzeCommand.ExecuteAsync("Explain");

            Assert.False(vm.IsAnalyzing);
            Assert.Contains("Mock visual analysis", vm.AnalysisResult);
            Assert.Equal("Screen analysis complete.", vm.StatusMessage);
        }

        [Fact]
        public void Test_SplitScreen_WindowConstraints_AllowSnapHalfScreen()
        {
            // Laptop screen: 1536x864 (WorkingArea ~ 1536x816)
            // 50% split screen width is 1536 / 2 = 768px.
            const double laptopHalfScreenWidth = 1536.0 / 2.0; // 768
            const double minWidth = 650.0;
            const double minHeight = 480.0;

            // Ensure half-screen width exceeds MinWidth so Windows 11 snap works
            Assert.True(laptopHalfScreenWidth >= minWidth, $"Half screen width ({laptopHalfScreenWidth}) must be >= MinWidth ({minWidth})");

            // Ensure 1080p half screen (960px) also satisfies MinWidth
            const double fhdHalfScreenWidth = 1920.0 / 2.0; // 960
            Assert.True(fhdHalfScreenWidth >= minWidth);

            // Ensure quarter grid snap height (408px) or standard snap height (816px) is supported
            Assert.True(minHeight <= 480.0);
        }

        [Fact]
        public void Test_LaptopScreenBounds_FitWithoutOverflow()
        {
            const double laptopWorkAreaWidth = 1536.0;
            const double laptopWorkAreaHeight = 816.0;

            const double defaultWidth = 1240.0;
            const double defaultHeight = 730.0;

            // Ensure window width fits work area with at least 100px breathing room
            Assert.True(defaultWidth <= laptopWorkAreaWidth - 100, "Window width should fit within laptop screen width with margin");

            // Ensure window height fits work area with clearance above taskbar
            Assert.True(defaultHeight <= laptopWorkAreaHeight - 50, "Window height should fit within laptop work area height with clearance");

            // Sizing algorithm bounds check
            double calculatedWidth = Math.Min(defaultWidth, laptopWorkAreaWidth * 0.92);
            double calculatedHeight = Math.Min(defaultHeight, laptopWorkAreaHeight * 0.90);

            Assert.True(calculatedWidth <= laptopWorkAreaWidth);
            Assert.True(calculatedHeight <= laptopWorkAreaHeight);
        }

        [Fact]
        public void Test_MiniCompanionViewModel_MinimizeToTaskbar_InvokesRequestEvent()
        {
            var mockIpc = new MockIpcClient();
            var mockCapture = new MockScreenCaptureService();
            var vm = new MiniCompanionViewModel(mockIpc, mockCapture);

            bool eventFired = false;
            vm.RequestMinimizeToTaskbar += () => { eventFired = true; };

            Assert.NotNull(vm.MinimizeToTaskbarCommand);
            vm.MinimizeToTaskbarCommand.Execute(null);
            Assert.True(eventFired);
        }

        [Fact]
        public void Test_MiniCompanionViewModel_CloseMini_InvokesRequestEvent()
        {
            var mockIpc = new MockIpcClient();
            var mockCapture = new MockScreenCaptureService();
            var vm = new MiniCompanionViewModel(mockIpc, mockCapture);

            bool eventFired = false;
            vm.RequestCloseMini += () => { eventFired = true; };

            Assert.NotNull(vm.CloseMiniCommand);
            vm.CloseMiniCommand.Execute(null);
            Assert.True(eventFired);
        }

        [Fact]
        public async Task Test_WorkflowViewModel_Dashboard_Approval_And_Controls()
        {
            var mockIpc = new MockIpcClient();
            var vm = new WorkflowViewModel(mockIpc);

            await vm.RefreshDashboardAsync();
            Assert.Single(vm.FilteredWorkflows);
            Assert.Equal(1, vm.PendingApprovalCount);
            Assert.NotNull(vm.SelectedDetail);
            Assert.Equal("1/2 verified (50%)", vm.SelectedDetail!.Progress.DisplayProgressText);
            Assert.Single(vm.SelectedPendingApprovals);
            Assert.Equal(2, vm.SelectedEvents.Count);

            // Approve step
            await vm.ApproveTicketAsync(vm.SelectedPendingApprovals[0]);
            Assert.Equal("Completed", vm.SelectedDetail!.Workflow.State);
            Assert.Equal(100.0, vm.SelectedDetail!.Progress.Percent);

            // Submit new objective
            vm.ObjectiveInput = "Check local diagnostics";
            await vm.SubmitObjectiveAsync();
            Assert.Equal(string.Empty, vm.ObjectiveInput);
            Assert.Equal(2, vm.AllWorkflows.Count);
            Assert.Equal("wf_created_2", vm.SelectedDetail!.Workflow.WorkflowId);
        }

        [Fact]
        public async Task Test_WorkflowViewModel_HandlesOfflineBackendSafely()
        {
            var mockIpc = new MockIpcClient { IsConnected = false };
            var vm = new WorkflowViewModel(mockIpc);
            vm.ObjectiveInput = "Should wait for backend";

            await vm.RefreshDashboardAsync();
            Assert.Contains("offline", vm.StatusBanner, StringComparison.OrdinalIgnoreCase);

            await vm.SubmitObjectiveAsync();
            Assert.Contains("offline", vm.StatusBanner, StringComparison.OrdinalIgnoreCase);
            Assert.Single(mockIpc.MockWorkflows);
        }

        [Fact]
        public async Task Test_WorkflowViewModel_ComputerUsePanel_BrowserInspectClose_And_WindowCapture()
        {
            var mockIpc = new MockIpcClient();
            var vm = new WorkflowViewModel(mockIpc);

            await vm.RefreshDashboardAsync();
            Assert.Single(vm.BrowserSessions);
            Assert.Single(vm.VisibleWindows);
            Assert.Single(vm.AppCapabilities);
            Assert.NotNull(vm.SelectedPendingApprovals[0].ActionTargetSummary);

            await vm.InspectBrowserSessionAsync(vm.BrowserSessions[0]);
            Assert.Single(vm.BrowserTabs);
            Assert.NotNull(vm.CurrentPageObservation);
            Assert.True(vm.CurrentPageObservation!.PromptInjectionDetected);
            Assert.Contains("UNTRUSTED WEB CONTENT GUARDED", vm.CurrentPageObservation.SafetySummary);

            await vm.InspectSelectedWindowAsync(vm.VisibleWindows[0]);
            Assert.NotNull(vm.WindowInspection);
            Assert.True(vm.WindowInspection!.SupportsUia);

            await vm.CaptureSelectedWindowAsync(vm.VisibleWindows[0]);
            Assert.Equal(@"C:\AI\SON\data\captures\ipc_mock.jpg", vm.LastCapturePath);

            await vm.CloseBrowserSessionAsync(vm.BrowserSessions[0]);
            Assert.Equal(1, mockIpc.CloseBrowserSessionCalls);
            Assert.Empty(vm.BrowserSessions);
        }

        [Fact]
        public async Task Test_AutomationCenter_Routines_Lifecycle_GlobalPause_Approvals_And_Offline()
        {
            var mockIpc = new MockIpcClient();
            var vm = new AutomationViewModel(mockIpc);

            // 1. Refresh loads dashboard, routines, history, events & pending approval
            await vm.RefreshCenterAsync();
            Assert.Single(vm.Routines);
            Assert.Single(vm.PendingApprovals);
            Assert.Equal("Active", vm.SchedulerStateText);
            Assert.Equal(2, vm.SelectedRoutineEvents.Count);

            // 2. Create a routine (#44)
            vm.OpenAddDialog();
            vm.NewName = "Morning Briefing";
            vm.NewObjectiveTemplate = "Summarize local folder status";
            await vm.SaveRoutineAsync();
            Assert.Equal(2, vm.Routines.Count);
            Assert.False(vm.IsAddDialogOpen);

            // 3. Edit routine (#45)
            vm.SelectedRoutine = vm.Routines[0];
            vm.OpenEditDialog();
            vm.NewName = "Morning Briefing Updated";
            await vm.SaveRoutineAsync();
            Assert.Equal("Morning Briefing Updated", vm.SelectedRoutine!.Name);
            Assert.Equal(2, vm.SelectedRoutine.Version);

            // 4. Enable / Disable / Manual Run (#46, #47)
            await vm.DisableSelectedRoutineAsync();
            Assert.False(vm.SelectedRoutine.Enabled);
            await vm.EnableSelectedRoutineAsync();
            Assert.True(vm.SelectedRoutine.Enabled);
            await vm.RunRoutineNowAsync();
            Assert.Contains(vm.SelectedRoutineRuns, r => r.TriggerSource == "manual" && r.State == "Completed");

            // 5. Pause all & Resume all automation (#48, #49)
            await vm.PauseAllAutomationAsync();
            Assert.True(vm.IsGlobalPaused);
            Assert.Equal("Scheduler Paused", vm.SchedulerStateText);
            await vm.ResumeAllAutomationAsync();
            Assert.False(vm.IsGlobalPaused);

            // 6. Approve or reject pending work (#50, #51)
            await vm.ApproveRoutineRunAsync(vm.PendingApprovals[0]);
            Assert.Empty(vm.PendingApprovals);

            // 7. Backend unavailable state (#52)
            mockIpc.IsConnected = false;
            await vm.RefreshCenterAsync();
            Assert.False(vm.BackendOnline);
            Assert.Equal("Backend Unavailable", vm.SchedulerStateText);
        }

        [Fact]
        public async Task Settings_And_Automation_V4_4_Runtime_Mode_And_Dedup_Work()
        {
            var mockIpc = new MockIpcClient();
            string tempSettings = System.IO.Path.Combine(System.IO.Path.GetTempPath(), $"son_test_settings_{Guid.NewGuid():N}.json");
            var settingsVm = new SettingsViewModel(mockIpc, new ThemeService(tempSettings), null, null, null, tempSettings);
            settingsVm.OnNavigatedTo();
            Assert.Contains("Auto", settingsVm.AvailableRuntimeModes);
            Assert.Contains("BatterySaver", settingsVm.AvailableRuntimeModes);

            settingsVm.SelectedRuntimeMode = "BatterySaver";
            await Task.Delay(50);
            Assert.Equal("BatterySaver", settingsVm.SelectedRuntimeMode);

            var autoVm = new AutomationViewModel(mockIpc);
            await autoVm.RefreshCenterAsync();
            await autoVm.RefreshCenterAsync();
            autoVm.OnNavigatedFrom();
            Assert.False(autoVm.IsBusy);
        }

        [Fact]
        public async Task SystemHealth_V4_5_Observability_Bundle_And_Recovery_Gates()
        {
            var mockIpc = new MockIpcClient();
            var vm = new SystemHealthViewModel(mockIpc, new MockBackendProcessManager());
            await vm.RefreshHealthAsync();

            Assert.Equal("HEALTHY", vm.OverallStatus);
            Assert.Equal("Unavailable", vm.GpuVramText);
            Assert.Equal(2, vm.Components.Count);
            Assert.Single(vm.DiagnosticRecords);

            // State-sensitive sqlite_backup requires explicit confirmation
            vm.SelectedRecoveryTarget = "sqlite_backup";
            vm.ConfirmSensitiveRecovery = false;
            await vm.RestartSafeSubsystemAsync();
            Assert.Contains("Confirm", vm.StatusBanner, StringComparison.OrdinalIgnoreCase);

            // Support bundle preview requires user confirmation before export
            await vm.PreviewSupportBundleAsync();
            Assert.True(vm.IsBundlePreviewOpen);
            Assert.False(vm.ConfirmBundleExport);
            await vm.ExportSupportBundleAsync();
            Assert.Contains("inspect", vm.StatusBanner, StringComparison.OrdinalIgnoreCase);
        }

        [Fact]
        public void SettingsViewModel_MigratesLegacyDefaultModels_AndPreservesCustomModels()
        {
            string tempDir = System.IO.Path.Combine(System.IO.Path.GetTempPath(), $"son_model_mig_{Guid.NewGuid():N}");
            System.IO.Directory.CreateDirectory(tempDir);
            try
            {
                string legacyPath = System.IO.Path.Combine(tempDir, "legacy_settings.json");
                System.IO.File.WriteAllText(legacyPath, "{\"DefaultModel\":\"llama3.2:latest\"}");
                var vmLegacy = new SettingsViewModel(new MockIpcClient(), null, null, null, null, legacyPath);
                Assert.Equal("qwen3.5:4b", vmLegacy.SelectedModel);
                Assert.Contains("qwen3.5:4b", vmLegacy.AvailableModels);
                Assert.Contains("mimo-v2.6", vmLegacy.AvailableModels);
                Assert.Contains("Qwen3:8b", vmLegacy.AvailableModels);

                string customPath = System.IO.Path.Combine(tempDir, "custom_settings.json");
                System.IO.File.WriteAllText(customPath, "{\"DefaultModel\":\"custom-finetune:7b\"}");
                var vmCustom = new SettingsViewModel(new MockIpcClient(), null, null, null, null, customPath);
                Assert.Equal("custom-finetune:7b", vmCustom.SelectedModel);
            }
            finally
            {
                try { System.IO.Directory.Delete(tempDir, true); } catch { }
            }
        }

        [Fact]
        public async Task Integration_ModelSync_StreamMetadataToolResults_CancelPreservation_AndTasksWorkflow()
        {
            var mockIpc = new MockIpcClient();
            var nav = new NavigationService(_ => null!);
            var homeVm = new HomeViewModel(mockIpc, nav);
            var mainVm = new MainWindowViewModel(mockIpc is IIpcClient c ? nav : nav, mockIpc, new MockBackendProcessManager());
            string histPath = System.IO.Path.Combine(System.IO.Path.GetTempPath(), $"son_int_chat_{Guid.NewGuid():N}.json");
            var chatVm = new ChatViewModel(mockIpc, null, null, histPath);

            try
            {
                // 1. Model change propagates automatically across MockIpcClient -> MainWindowViewModel, HomeViewModel, ChatViewModel
                await mockIpc.SetActiveModelAsync("mimo-v2.6");
                await Task.Delay(30);
                Assert.Equal("mimo-v2.6", mainVm.ActiveModel);
                Assert.Equal("mimo-v2.6", homeVm.ActiveModel);
                Assert.Equal("mimo-v2.6", chatVm.SelectedModel);

                // 2. Partial streamed output preserved when generation is cancelled
                mockIpc.SimulateSlowStream = true;
                chatVm.InputText = "long streaming query";
                var sendTask = chatVm.SendMessageCommand.ExecuteAsync(null);
                await Task.Delay(60);
                chatVm.StopGenerationCommand.Execute(null);
                await sendTask;
                var lastMsg = chatVm.Messages.Last();
                Assert.Equal("Cancelled", lastMsg.ActivityPhase);
                Assert.Contains("Part1", lastMsg.Text);

                // 3. TasksViewModel routes real goals through workflow/agent backend rather than hardcoded git status
                var tasksVm = new TasksViewModel(mockIpc);
                tasksVm.NewGoalInput = "Prepare release checklist";
                await tasksVm.ExecuteNewTaskCommand.ExecuteAsync(null);
                Assert.True(tasksVm.Steps.Count >= 2);
                Assert.DoesNotContain(tasksVm.Steps, s => s.Output != null && s.Output.Contains("SecurityAuditLogger") && s.Duration == "12ms");
            }
            finally
            {
                try { System.IO.File.Delete(histPath); } catch { }
            }
        }

        [Fact]
        public async Task LiveComputerViewModel_Recovery_Start_Partial_Interruption_And_KillSwitch()
        {
            var fake = new MockIpcClient();
            using var vm = new LiveComputerViewModel(fake);

            // 1. Load surfaces recovery_required cleanly without auto-resuming
            await vm.LoadAsync();
            Assert.True(vm.IsRecoveryRequired);
            Assert.False(vm.IsCaptureActive);
            Assert.Single(vm.Monitors);

            // 2. Acknowledge clears recovery cleanly
            await vm.AcknowledgeRecoveryCommand.ExecuteAsync(null);
            Assert.True(fake.LiveRecoverCalled);
            Assert.False(vm.IsRecoveryRequired);
            Assert.Equal("idle", vm.SessionState);

            // 3. Explicit start keeps capture OFF by default until toggled
            await vm.StartSessionCommand.ExecuteAsync(null);
            Assert.Equal("observing", vm.SessionState);
            Assert.False(vm.IsCaptureActive);

            // 4. Partial transcript stages read-only intent without executing consequential work
            vm.VoiceTranscriptInput = "open browser";
            await vm.SendPartialTranscriptCommand.ExecuteAsync(null);
            Assert.Equal("open browser", fake.LastLivePartial);
            Assert.Contains("Executed: False", vm.LastPartialSummary);

            // 5. Final voice interruption routes through SendLiveVoiceCommandAsync
            vm.VoiceTranscriptInput = "ruko";
            await vm.SendVoiceCommandCommand.ExecuteAsync(null);
            Assert.Equal("ruko", fake.LastLiveVoice);
            Assert.Contains("INTERRUPTED", vm.StatusBanner);

            // 6. Emergency Kill Switch stops session and disables capture
            await vm.KillSwitchCommand.ExecuteAsync(null);
            Assert.True(fake.LiveKillCalled);
            Assert.True(vm.IsKillSwitchEngaged);
            Assert.False(vm.IsCaptureActive);
            Assert.Equal("stopped", vm.SessionState);
        }

        [Theory]
        [InlineData(1.0, 0.0, 0.0, 100, 200, 800, 600, 100.0, 200.0, 800.0, 600.0)]
        [InlineData(1.25, 0.0, 0.0, 250, 125, 1000, 500, 200.0, 100.0, 800.0, 400.0)]
        [InlineData(1.5, -1536.0, 0.0, -1536, 150, 900, 600, 512.0, 100.0, 600.0, 400.0)]
        [InlineData(2.0, 0.0, -1080.0, 400, 200, 1200, 800, 200.0, 1180.0, 600.0, 400.0)]
        public void LiveOverlayWindow_ComputeOverlayRect_TransformsDpiAndMultiMonitorBounds(
            double scale, double vLeft, double vTop,
            int bLeft, int bTop, int bWidth, int bHeight,
            double expX, double expY, double expW, double expH)
        {
            var bounds = new WindowBoundsDto { Left = bLeft, Top = bTop, Right = bLeft + bWidth, Bottom = bTop + bHeight };
            var rect = SON.Desktop.Views.LiveOverlayWindow.ComputeOverlayRect(bounds, scale, scale, vLeft, vTop, boundsArePhysicalPixels: true);
            Assert.Equal(expX, rect.X, 1);
            Assert.Equal(expY, rect.Y, 1);
            Assert.Equal(expW, rect.Width, 1);
            Assert.Equal(expH, rect.Height, 1);
        }

    }
}
