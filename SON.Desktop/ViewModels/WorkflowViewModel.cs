// SON.Desktop/ViewModels/WorkflowViewModel.cs — Autonomous Agent & Durable Workflow Workspace ViewModel
//
// Architectural role in SON.Desktop:
//   - Drives the Workflows page for SON V4 durable multi-step plans: submission (`workflow.create`),
//     filtering, step/checkpoint inspection, step-level approvals (`workflow.approve`/`reject`), pause/resume/cancel/retry/replan,
//     and incremental event log streaming (`workflow.get_events` using `_lastEventSeq`).
//   - Also hosts the embedded V4.1 Computer Use & Browser Session side panel (window UIA inspection, capture, and browser tabs).
//   - Polls non-terminal workflows every 2s while active via OnNavigatedTo/OnNavigatedFrom.
using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// ViewModel for managing durable multi-step workflows, approval gates, event logs,
    /// and embedded browser/window computer-use inspection.
    /// </summary>
    public partial class WorkflowViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private CancellationTokenSource? _pollCts;
        private string? _lastEventWorkflowId;
        private long _lastEventSeq;

        [ObservableProperty]
        private string objectiveInput = string.Empty;

        [ObservableProperty]
        private bool autoExecuteOnPlan = true;

        [ObservableProperty]
        private string selectedFilter = "All";

        [ObservableProperty]
        private bool isBusy = false;

        [ObservableProperty]
        private string statusBanner = "Ready — submit an objective to plan and monitor a durable workflow.";

        [ObservableProperty]
        private int activeCount = 0;

        [ObservableProperty]
        private int completedCount = 0;

        [ObservableProperty]
        private int failedCount = 0;

        [ObservableProperty]
        private int pausedCount = 0;

        [ObservableProperty]
        private int pendingApprovalCount = 0;

        [ObservableProperty]
        private int recoveryRequiredCount = 0;

        [ObservableProperty]
        private WorkflowListItemDto? selectedWorkflowItem;

        [ObservableProperty]
        private WorkflowDetailDto? selectedDetail;

        [ObservableProperty]
        private WorkflowStepDto? inspectedStep;

        [ObservableProperty]
        private bool showComputerUsePanel = true;

        [ObservableProperty]
        private BrowserSessionDto? selectedBrowserSession;

        [ObservableProperty]
        private PageObservationDto? currentPageObservation;

        [ObservableProperty]
        private VisibleWindowDto? selectedVisibleWindow;

        [ObservableProperty]
        private WindowInspectionReportDto? windowInspection;

        [ObservableProperty]
        private string? lastCapturePath;

        [ObservableProperty]
        private string computerUseSummary = "Isolated Browser & Windows UIA ready (zero cookies or credentials imported).";

        public ObservableCollection<WorkflowListItemDto> AllWorkflows { get; } = new();
        public ObservableCollection<WorkflowListItemDto> FilteredWorkflows { get; } = new();
        public ObservableCollection<WorkflowStepDto> SelectedSteps { get; } = new();
        public ObservableCollection<WorkflowApprovalDto> SelectedPendingApprovals { get; } = new();
        public ObservableCollection<WorkflowEventDto> SelectedEvents { get; } = new();
        public ObservableCollection<string> RecentActivityFeed { get; } = new();
        public ObservableCollection<BrowserSessionDto> BrowserSessions { get; } = new();
        public ObservableCollection<BrowserTabDto> BrowserTabs { get; } = new();
        public ObservableCollection<VisibleWindowDto> VisibleWindows { get; } = new();
        public ObservableCollection<AppCapabilityDto> AppCapabilities { get; } = new();
        public ObservableCollection<InstalledBrowserDto> InstalledBrowsers { get; } = new();

        public IReadOnlyList<string> AvailableFilters { get; } = new[]
        {
            "All",
            "Active",
            "AwaitingApproval",
            "Paused",
            "RecoveryRequired",
            "Completed",
            "Failed",
            "Cancelled"
        };

        public WorkflowViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
        }

        /// <summary>Refreshes workflow list and computer-use status and starts 2s live polling when active.</summary>
        public override void OnNavigatedTo()
        {
            _ = RefreshDashboardAsync();
            StartPolling();
        }

        /// <summary>Cancels background workflow polling when navigating away.</summary>
        public override void OnNavigatedFrom()
        {
            _pollCts?.Cancel();
            _pollCts?.Dispose();
            _pollCts = null;
        }

        /// <summary>
        /// Polls the currently selected non-terminal workflow and dashboard list every 2 seconds.
        /// </summary>
        private void StartPolling()
        {
            _pollCts?.Cancel();
            _pollCts?.Dispose();
            _pollCts = new CancellationTokenSource();
            var token = _pollCts.Token;

            _ = Task.Run(async () =>
            {
                while (!token.IsCancellationRequested)
                {
                    try
                    {
                        await Task.Delay(2000, token);
                        if (token.IsCancellationRequested || !_ipcClient.IsConnected) continue;
                        if (SelectedDetail != null && !SelectedDetail.Workflow.IsTerminal)
                        {
                            await RefreshSelectedWorkflowAsync(token);
                            await RefreshDashboardListOnlyAsync(token);
                        }
                    }
                    catch (OperationCanceledException)
                    {
                        break;
                    }
                    catch
                    {
                        // Keep background polling resilient across transient pipe drops
                    }
                }
            }, token);
        }

        partial void OnSelectedFilterChanged(string value)
        {
            ApplyFilter();
        }

        partial void OnSelectedWorkflowItemChanged(WorkflowListItemDto? value)
        {
            if (value != null)
            {
                _ = LoadWorkflowDetailAsync(value.Workflow.WorkflowId);
            }
        }

        [RelayCommand]
        public async Task RefreshDashboardAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                StatusBanner = "Backend IPC offline — waiting for connection before loading workflows.";
                return;
            }
            await RefreshDashboardListOnlyAsync(CancellationToken.None);
            await RefreshComputerUseAsync();
            if (SelectedWorkflowItem != null)
            {
                await LoadWorkflowDetailAsync(SelectedWorkflowItem.Workflow.WorkflowId);
            }
            else if (AllWorkflows.Count > 0)
            {
                SelectedWorkflowItem = AllWorkflows[0];
            }
        }

        private async Task RefreshDashboardListOnlyAsync(CancellationToken ct)
        {
            var res = await _ipcClient.ListWorkflowsAsync(null, 50, ct);
            if (res == null)
            {
                RunOnUi(() => StatusBanner = "Unable to query workflow list (backend disconnected or unavailable).");
                return;
            }

            RunOnUi(() =>
            {
                string? currentSelectedId = SelectedWorkflowItem?.Workflow.WorkflowId;
                AllWorkflows.Clear();
                foreach (var item in res.Workflows)
                {
                    AllWorkflows.Add(item);
                }

                ActiveCount = AllWorkflows.Count(w => w.Workflow.State is "Planning" or "Ready" or "Running" or "WaitingForUser");
                CompletedCount = AllWorkflows.Count(w => w.Workflow.State == "Completed");
                FailedCount = AllWorkflows.Count(w => w.Workflow.State == "Failed");
                PausedCount = AllWorkflows.Count(w => w.Workflow.State == "Paused");
                PendingApprovalCount = AllWorkflows.Count(w => w.Workflow.State == "AwaitingApproval" || w.PendingApprovals > 0);
                RecoveryRequiredCount = AllWorkflows.Count(w => w.Workflow.State == "RecoveryRequired");

                RecentActivityFeed.Clear();
                foreach (var w in AllWorkflows.Take(8))
                {
                    RecentActivityFeed.Add($"[{w.Workflow.State}] {w.Workflow.Objective} — {w.Progress.DisplayProgressText}");
                }

                ApplyFilter();

                if (!string.IsNullOrEmpty(currentSelectedId))
                {
                    SelectedWorkflowItem = FilteredWorkflows.FirstOrDefault(w => w.Workflow.WorkflowId == currentSelectedId)
                        ?? AllWorkflows.FirstOrDefault(w => w.Workflow.WorkflowId == currentSelectedId);
                }
            });
        }

        private void ApplyFilter()
        {
            FilteredWorkflows.Clear();
            IEnumerable<WorkflowListItemDto> matches = SelectedFilter switch
            {
                "Active" => AllWorkflows.Where(w => w.Workflow.IsActive),
                "AwaitingApproval" => AllWorkflows.Where(w => w.Workflow.State == "AwaitingApproval" || w.PendingApprovals > 0),
                "Paused" => AllWorkflows.Where(w => w.Workflow.State == "Paused"),
                "RecoveryRequired" => AllWorkflows.Where(w => w.Workflow.State == "RecoveryRequired"),
                "Completed" => AllWorkflows.Where(w => w.Workflow.State == "Completed"),
                "Failed" => AllWorkflows.Where(w => w.Workflow.State == "Failed"),
                "Cancelled" => AllWorkflows.Where(w => w.Workflow.State == "Cancelled"),
                _ => AllWorkflows
            };
            foreach (var item in matches)
            {
                FilteredWorkflows.Add(item);
            }
        }

        public async Task LoadWorkflowDetailAsync(string workflowId)
        {
            var detail = await _ipcClient.GetWorkflowAsync(workflowId);
            var events = await _ipcClient.GetWorkflowEventsAsync(workflowId, 0);
            if (detail == null) return;

            ApplyDetailOnUi(detail, events);
        }

        /// <summary>
        /// Fetches the selected workflow's full detail and appends only new events since <c>_lastEventSeq</c>.
        /// </summary>
        private async Task RefreshSelectedWorkflowAsync(CancellationToken ct)
        {
            var id = SelectedDetail?.Workflow.WorkflowId;
            if (string.IsNullOrEmpty(id)) return;
            var detail = await _ipcClient.GetWorkflowAsync(id, ct);
            long sinceSeq = string.Equals(_lastEventWorkflowId, id, StringComparison.Ordinal) ? _lastEventSeq : 0;
            var events = await _ipcClient.GetWorkflowEventsAsync(id, sinceSeq, ct);
            if (detail != null)
            {
                ApplyDetailOnUi(detail, events, appendEvents: sinceSeq > 0);
            }
        }

        /// <summary>
        /// Projects a <see cref="WorkflowDetailDto"/> onto UI-bound observable collections on the Dispatcher thread.
        /// </summary>
        private void ApplyDetailOnUi(WorkflowDetailDto detail, List<WorkflowEventDto>? events, bool appendEvents = false)
        {
            RunOnUi(() =>
            {
                string? inspectedId = InspectedStep?.StepId;
                SelectedDetail = detail;

                SelectedSteps.Clear();
                foreach (var s in detail.Steps)
                {
                    SelectedSteps.Add(s);
                }

                SelectedPendingApprovals.Clear();
                foreach (var a in detail.Approvals.Where(a => a.IsPending))
                {
                    var matchingStep = detail.Steps.FirstOrDefault(s => s.StepId == a.StepId);
                    a.ActionTargetSummary = BuildApprovalTargetSummary(a, matchingStep);
                    SelectedPendingApprovals.Add(a);
                }

                if (events != null)
                {
                    if (!appendEvents || !string.Equals(_lastEventWorkflowId, detail.Workflow.WorkflowId, StringComparison.Ordinal))
                    {
                        SelectedEvents.Clear();
                    }
                    foreach (var ev in events)
                    {
                        SelectedEvents.Add(ev);
                        if (ev.Seq > _lastEventSeq)
                        {
                            _lastEventSeq = ev.Seq;
                        }
                    }
                    _lastEventWorkflowId = detail.Workflow.WorkflowId;
                }

                InspectedStep = !string.IsNullOrEmpty(inspectedId)
                    ? SelectedSteps.FirstOrDefault(s => s.StepId == inspectedId)
                    : SelectedSteps.FirstOrDefault();

                if (!string.IsNullOrEmpty(detail.ErrorMessage))
                {
                    StatusBanner = $"Error: {detail.ErrorMessage}";
                }
                else
                {
                    StatusBanner = $"Workflow {detail.Workflow.WorkflowId} [{detail.Workflow.State}] — {detail.Progress.DisplayProgressText}";
                }
            });
        }

        /// <summary>Creates, auto-plans, and optionally auto-executes a new durable workflow from <see cref="ObjectiveInput"/>.</summary>
        [RelayCommand]
        public async Task SubmitObjectiveAsync()
        {
            if (string.IsNullOrWhiteSpace(ObjectiveInput))
            {
                StatusBanner = "Enter a workflow objective first.";
                return;
            }
            if (!_ipcClient.IsConnected)
            {
                StatusBanner = "Backend offline — cannot submit workflow.";
                return;
            }

            IsBusy = true;
            try
            {
                string goal = ObjectiveInput.Trim();
                StatusBanner = $"Planning durable workflow for: {goal}...";
                var detail = await _ipcClient.CreateWorkflowAsync(goal, autoPlan: true, autoExecute: AutoExecuteOnPlan);
                if (detail == null)
                {
                    StatusBanner = "Workflow creation failed — IPC connection dropped.";
                    return;
                }
                if (!string.IsNullOrEmpty(detail.ErrorMessage))
                {
                    StatusBanner = detail.ErrorMessage;
                }
                else
                {
                    ObjectiveInput = string.Empty;
                }

                await RefreshDashboardListOnlyAsync(CancellationToken.None);
                if (!string.IsNullOrEmpty(detail.Workflow.WorkflowId))
                {
                    var events = await _ipcClient.GetWorkflowEventsAsync(detail.Workflow.WorkflowId, 0);
                    ApplyDetailOnUi(detail, events);
                    SelectedWorkflowItem = AllWorkflows.FirstOrDefault(w => w.Workflow.WorkflowId == detail.Workflow.WorkflowId);
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        /// <summary>
        /// Shared helper that applies the updated workflow state returned by approve/reject/pause/resume/cancel/retry/replan RPCs.
        /// </summary>
        private async Task ApplyTransitionResultAsync(WorkflowDetailDto? updated, string actionName)
        {
            if (updated == null)
            {
                RunOnUi(() => StatusBanner = $"{actionName} failed: backend returned no response.");
                return;
            }
            if (!string.IsNullOrEmpty(updated.ErrorMessage) || string.IsNullOrEmpty(updated.Workflow.WorkflowId))
            {
                string err = string.IsNullOrEmpty(updated.ErrorMessage) ? "Operation rejected by workflow state machine." : updated.ErrorMessage!;
                RunOnUi(() => StatusBanner = $"{actionName} rejected: {err}");
                return;
            }
            var events = await _ipcClient.GetWorkflowEventsAsync(updated.Workflow.WorkflowId, 0);
            ApplyDetailOnUi(updated, events);
            await RefreshDashboardListOnlyAsync(CancellationToken.None);
        }

        [RelayCommand]
        public async Task ApproveTicketAsync(WorkflowApprovalDto? approval)
        {
            if (approval == null || SelectedDetail == null) return;
            IsBusy = true;
            try
            {
                var updated = await _ipcClient.ApproveWorkflowStepAsync(SelectedDetail.Workflow.WorkflowId, approval.ApprovalId, autoResume: true);
                await ApplyTransitionResultAsync(updated, "Approve step");
            }
            catch (Exception ex) { RunOnUi(() => StatusBanner = $"Approve failed: {ex.Message}"); }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task RejectTicketAsync(WorkflowApprovalDto? approval)
        {
            if (approval == null || SelectedDetail == null) return;
            IsBusy = true;
            try
            {
                var updated = await _ipcClient.RejectWorkflowStepAsync(SelectedDetail.Workflow.WorkflowId, approval.ApprovalId, "Rejected from WPF Workflow Gateway");
                await ApplyTransitionResultAsync(updated, "Reject step");
            }
            catch (Exception ex) { RunOnUi(() => StatusBanner = $"Reject failed: {ex.Message}"); }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task PauseSelectedAsync()
        {
            if (SelectedDetail == null) return;
            IsBusy = true;
            try
            {
                var updated = await _ipcClient.PauseWorkflowAsync(SelectedDetail.Workflow.WorkflowId);
                await ApplyTransitionResultAsync(updated, "Pause workflow");
            }
            catch (Exception ex) { RunOnUi(() => StatusBanner = $"Pause failed: {ex.Message}"); }
            finally { IsBusy = false; }
        }

        [RelayCommand]
        public async Task ResumeSelectedAsync()
        {
            if (SelectedDetail == null) return;
            IsBusy = true;
            try
            {
                var updated = await _ipcClient.ResumeWorkflowAsync(SelectedDetail.Workflow.WorkflowId);
                await ApplyTransitionResultAsync(updated, "Resume workflow");
            }
            catch (Exception ex) { RunOnUi(() => StatusBanner = $"Resume failed: {ex.Message}"); }
            finally { IsBusy = false; }
        }

        [RelayCommand]
        public async Task CancelSelectedAsync()
        {
            if (SelectedDetail == null) return;
            IsBusy = true;
            try
            {
                var updated = await _ipcClient.CancelWorkflowAsync(SelectedDetail.Workflow.WorkflowId);
                await ApplyTransitionResultAsync(updated, "Cancel workflow");
            }
            catch (Exception ex) { RunOnUi(() => StatusBanner = $"Cancel failed: {ex.Message}"); }
            finally { IsBusy = false; }
        }

        [RelayCommand]
        public async Task RetrySelectedStepAsync(WorkflowStepDto? step)
        {
            if (step == null || SelectedDetail == null) return;
            IsBusy = true;
            try
            {
                var updated = await _ipcClient.RetryWorkflowStepAsync(SelectedDetail.Workflow.WorkflowId, step.StepId, autoResume: true);
                await ApplyTransitionResultAsync(updated, "Retry step");
            }
            catch (Exception ex) { RunOnUi(() => StatusBanner = $"Retry failed: {ex.Message}"); }
            finally { IsBusy = false; }
        }

        [RelayCommand]
        public async Task ReplanSelectedAsync()
        {
            if (SelectedDetail == null) return;
            IsBusy = true;
            try
            {
                var updated = await _ipcClient.PlanWorkflowAsync(SelectedDetail.Workflow.WorkflowId, autoExecute: AutoExecuteOnPlan, isRevision: true);
                await ApplyTransitionResultAsync(updated, "Replan workflow");
            }
            catch (Exception ex) { RunOnUi(() => StatusBanner = $"Replan failed: {ex.Message}"); }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public void InspectStep(WorkflowStepDto? step)
        {
            if (step != null)
            {
                InspectedStep = step;
            }
        }

        [RelayCommand]
        public void SetFilter(string? filter)
        {
            if (!string.IsNullOrWhiteSpace(filter))
            {
                SelectedFilter = filter;
            }
        }

        [RelayCommand]
        public void ToggleComputerUsePanel()
        {
            ShowComputerUsePanel = !ShowComputerUsePanel;
        }

        [RelayCommand]
        public async Task RefreshComputerUseAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var status = await _ipcClient.GetComputerUseStatusAsync();
            if (status == null) return;

            RunOnUi(() =>
            {
                string? currentSid = SelectedBrowserSession?.SessionId;
                BrowserSessions.Clear();
                foreach (var s in status.BrowserSessions) BrowserSessions.Add(s);

                InstalledBrowsers.Clear();
                foreach (var b in status.InstalledBrowsers) InstalledBrowsers.Add(b);

                VisibleWindows.Clear();
                foreach (var w in status.Windows) VisibleWindows.Add(w);

                AppCapabilities.Clear();
                foreach (var app in status.Applications) AppCapabilities.Add(app);

                SelectedBrowserSession = !string.IsNullOrEmpty(currentSid)
                    ? BrowserSessions.FirstOrDefault(s => s.SessionId == currentSid) ?? BrowserSessions.FirstOrDefault()
                    : BrowserSessions.FirstOrDefault();

                if (SelectedVisibleWindow == null && VisibleWindows.Count > 0)
                {
                    SelectedVisibleWindow = VisibleWindows[0];
                }

                ComputerUseSummary =
                    $"{InstalledBrowsers.Count} browser(s), {BrowserSessions.Count} active session(s), {VisibleWindows.Count} window(s) — Isolated profile boundary active.";
            });
        }

        [RelayCommand]
        public async Task InspectBrowserSessionAsync(BrowserSessionDto? session)
        {
            var target = session ?? SelectedBrowserSession;
            if (target == null || !_ipcClient.IsConnected) return;

            SelectedBrowserSession = target;
            var tabs = await _ipcClient.ListBrowserTabsAsync(target.SessionId);
            var obs = await _ipcClient.InspectBrowserTabAsync(target.SessionId, target.ActiveTabId);

            RunOnUi(() =>
            {
                BrowserTabs.Clear();
                foreach (var t in tabs) BrowserTabs.Add(t);
                CurrentPageObservation = obs;
                if (obs != null)
                {
                    ComputerUseSummary = $"Inspected browser {target.SessionId}: {obs.Url} ({obs.SafetySummary})";
                }
            });
        }

        [RelayCommand]
        public async Task CloseBrowserSessionAsync(BrowserSessionDto? session)
        {
            var target = session ?? SelectedBrowserSession;
            if (target == null || !_ipcClient.IsConnected) return;

            bool closed = await _ipcClient.CloseBrowserSessionAsync(target.SessionId);
            if (closed)
            {
                RunOnUi(() =>
                {
                    BrowserSessions.Remove(target);
                    if (SelectedBrowserSession?.SessionId == target.SessionId)
                    {
                        SelectedBrowserSession = BrowserSessions.FirstOrDefault();
                        BrowserTabs.Clear();
                        CurrentPageObservation = null;
                    }
                    ComputerUseSummary = $"Closed isolated browser session {target.SessionId}.";
                });
            }
        }

        [RelayCommand]
        public async Task InspectSelectedWindowAsync(VisibleWindowDto? window)
        {
            var target = window ?? SelectedVisibleWindow;
            if (target == null || !_ipcClient.IsConnected || string.IsNullOrWhiteSpace(target.Title)) return;

            SelectedVisibleWindow = target;
            var report = await _ipcClient.InspectWindowAsync(target.Title);
            if (report != null)
            {
                RunOnUi(() =>
                {
                    WindowInspection = report;
                    ComputerUseSummary = $"Inspected window: {report.SummaryText}";
                });
            }
        }

        [RelayCommand]
        public async Task CaptureSelectedWindowAsync(VisibleWindowDto? window)
        {
            var target = window ?? SelectedVisibleWindow;
            if (target == null || !_ipcClient.IsConnected || string.IsNullOrWhiteSpace(target.Title)) return;

            SelectedVisibleWindow = target;
            var capture = await _ipcClient.CaptureWindowAsync(target.Title);
            if (capture != null && !string.IsNullOrEmpty(capture.ImagePath))
            {
                RunOnUi(() =>
                {
                    LastCapturePath = capture.ImagePath;
                    ComputerUseSummary = $"Captured {capture.Window.Title} ({capture.ByteCount} bytes) -> {capture.ImagePath}";
                });
            }
        }

        /// <summary>Formats a concise summary of the target tool and arguments for a pending step approval card.</summary>
        private static string BuildApprovalTargetSummary(WorkflowApprovalDto approval, WorkflowStepDto? step)
        {
            if (step == null)
            {
                return $"Tool: {approval.ToolName} · ArgsHash: {approval.ArgsHash}";
            }

            string preview = step.ArgumentsPreview;
            if (preview.Length > 140)
            {
                preview = preview[..140] + "...";
            }
            return $"Step '{step.Title}' · Tool: {approval.ToolName} · Args: {preview}";
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
