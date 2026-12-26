// SON.Desktop/ViewModels/AutomationViewModel.cs — SON V4.2 Centralized Background Automation Center
//
// Architectural role in SON.Desktop:
//   - Manages persistent scheduled and event-triggered routines (`routine.list/create/update/delete/duplicate/run_now`),
//     global safety controls (`automation.pause_all/resume_all/stop_active`), routine approval queues,
//     notification/quiet-hours preferences, and Windows login startup / tray persistence toggles.
//   - Uses fingerprint strings (`_lastRoutinesFingerprint`, `_lastApprovalsFingerprint`, `_lastNotificationsFingerprint`)
//     during 3s polling so WPF ListBox/Selection state is not reset unnecessarily when data is unchanged.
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
    /// ViewModel for the Background Automation Center covering routine CRUD, trigger editors,
    /// run/event history, pending routine approvals, and global scheduler safety switches.
    /// </summary>
    public partial class AutomationViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly INavigationService? _navigationService;
        private readonly TrayService? _trayService;
        private readonly IConfirmationService? _confirmationService;
        private CancellationTokenSource? _pollCts;
        private string _lastRoutinesFingerprint = string.Empty;
        private string _lastApprovalsFingerprint = string.Empty;
        private string _lastNotificationsFingerprint = string.Empty;
        private bool _preferencesLoadedOnce;

        [ObservableProperty] private BackgroundRoutineDto? selectedRoutine;
        [ObservableProperty] private bool isBusy = false;
        [ObservableProperty] private string statusMessage = "SON V4.2 Automation Center ready.";
        [ObservableProperty] private string naturalRoutinePrompt = string.Empty;

        // Dashboard & Scheduler State
        [ObservableProperty] private bool backendOnline = true;
        [ObservableProperty] private bool isGlobalPaused = false;
        [ObservableProperty] private string schedulerStateText = "Active";
        [ObservableProperty] private int totalRoutinesCount = 0;
        [ObservableProperty] private int enabledRoutinesCount = 0;
        [ObservableProperty] private int disabledRoutinesCount = 0;
        [ObservableProperty] private int activeRunsCount = 0;
        [ObservableProperty] private int waitingApprovalsCount = 0;
        [ObservableProperty] private int failedRunsCount = 0;
        [ObservableProperty] private int queuedTriggersCount = 0;
        [ObservableProperty] private int recoveryRequiredCount = 0;
        [ObservableProperty] private string lastSuccessfulExecutionText = "Never";
        [ObservableProperty] private string hostTimezoneText = "Local";

        // Create / Edit Dialog Fields
        [ObservableProperty] private bool isAddDialogOpen = false;
        [ObservableProperty] private bool isEditingRoutine = false;
        [ObservableProperty] private string? editingRoutineId;
        [ObservableProperty] private string newName = string.Empty;
        [ObservableProperty] private string newDescription = string.Empty;
        [ObservableProperty] private string newObjectiveTemplate = string.Empty;
        [ObservableProperty] private string newTriggerType = "CalendarDaily";
        [ObservableProperty] private int newIntervalMinutes = 60;
        [ObservableProperty] private string newDailyTime = "08:00";
        [ObservableProperty] private string newTimezone = "Local";
        [ObservableProperty] private string newMonitorDir = string.Empty;
        [ObservableProperty] private string newProcessFilter = "notepad.exe";
        [ObservableProperty] private string newAutonomyProfile = "assisted";
        [ObservableProperty] private string newMissedRunPolicy = "skip";
        [ObservableProperty] private string newOverlapPolicy = "skip";

        // Notification Preferences & Background Runtime Controls
        [ObservableProperty] private bool notifyApprovals = true;
        [ObservableProperty] private bool notifyFailures = true;
        [ObservableProperty] private bool notifyCompletions = false;
        [ObservableProperty] private bool quietHoursEnabled = false;
        [ObservableProperty] private int quietStartHour = 22;
        [ObservableProperty] private int quietEndHour = 7;
        [ObservableProperty] private bool hideSensitiveOnLockScreen = true;
        [ObservableProperty] private bool continueInTray = true;
        [ObservableProperty] private bool startAtLoginEnabled = StartupManager.IsStartAtLoginEnabled();

        public string StartupDisclosure => StartupManager.DisclosureText;

        public IReadOnlyList<string> TriggerTypeChoices { get; } = new[]
        {
            "CalendarDaily",
            "Interval",
            "OneTime",
            "Filesystem",
            "ProcessExit",
            "Condition",
            "Manual"
        };

        public IReadOnlyList<string> AutonomyChoices { get; } = new[]
        {
            "observe_only",
            "assisted",
            "bounded_autonomous"
        };

        public IReadOnlyList<string> MissedRunChoices { get; } = new[]
        {
            "skip",
            "run_once_after_restart",
            "bounded_catch_up"
        };

        public IReadOnlyList<string> OverlapChoices { get; } = new[]
        {
            "skip",
            "coalesce",
            "bounded_queue"
        };

        public ObservableCollection<BackgroundRoutineDto> Routines { get; } = new();
        public ObservableCollection<RoutineRunDto> SelectedRoutineRuns { get; } = new();
        public ObservableCollection<RoutineEventDto> SelectedRoutineEvents { get; } = new();
        public ObservableCollection<RoutineRunDto> PendingApprovals { get; } = new();
        public ObservableCollection<EventSourceHealthDto> SourceHealthItems { get; } = new();
        public ObservableCollection<RoutineNotificationDto> Notifications { get; } = new();

        public AutomationViewModel(
            IIpcClient ipcClient,
            INavigationService? navigationService = null,
            TrayService? trayService = null,
            IConfirmationService? confirmationService = null)
        {
            _ipcClient = ipcClient;
            _navigationService = navigationService;
            _trayService = trayService;
            _confirmationService = confirmationService;
            if (_trayService != null)
            {
                continueInTray = _trayService.ContinueRunningInTray;
            }
        }

        /// <summary>Loads automation center status and begins 3s background polling.</summary>
        public override void OnNavigatedTo()
        {
            _ = RefreshCenterAsync();
            StartPolling();
        }

        /// <summary>Stops automation polling when navigating away from the page.</summary>
        public override void OnNavigatedFrom()
        {
            _pollCts?.Cancel();
            _pollCts?.Dispose();
            _pollCts = null;
        }

        private void StartPolling()
        {
            _pollCts?.Cancel();
            _pollCts?.Dispose();
            _pollCts = new CancellationTokenSource();
            var ct = _pollCts.Token;

            _ = Task.Run(async () =>
            {
                while (!ct.IsCancellationRequested)
                {
                    try
                    {
                        await Task.Delay(3000, ct);
                        if (ct.IsCancellationRequested) break;
                        await RefreshCenterAsync(ct);
                    }
                    catch (OperationCanceledException)
                    {
                        break;
                    }
                    catch { }
                }
            }, ct);
        }

        partial void OnSelectedRoutineChanged(BackgroundRoutineDto? value)
        {
            if (value != null && _ipcClient.IsConnected)
            {
                _ = LoadSelectedRoutineHistoryAsync(value.RoutineId);
            }
        }

        partial void OnContinueInTrayChanged(bool value)
        {
            if (_trayService != null)
            {
                _trayService.ContinueRunningInTray = value;
            }
        }

        /// <summary>
        /// Fetches scheduler status, routines, and recent runs concurrently, updating observable collections
        /// only when their content fingerprints change to preserve list selection and scroll position.
        /// </summary>
        [RelayCommand]
        public async Task RefreshCenterAsync(CancellationToken ct = default)
        {
            if (!_ipcClient.IsConnected)
            {
                RunOnUi(() =>
                {
                    BackendOnline = false;
                    SchedulerStateText = "Backend Unavailable";
                    StatusMessage = "Backend IPC disconnected — scheduler state unknown until backend reconnects.";
                });
                return;
            }

            var statusTask = _ipcClient.GetAutomationCenterStatusAsync(ct);
            var routinesTask = _ipcClient.ListBackgroundRoutinesAsync(ct);
            var allRunsTask = _ipcClient.GetRoutineRunsAsync(null, 50, ct);
            await Task.WhenAll(statusTask, routinesTask, allRunsTask);
            var statusResp = statusTask.Result;
            var routines = routinesTask.Result;
            var allRuns = allRunsTask.Result;

            bool selectionChanged = false;
            string? selectedId = null;

            RunOnUi(() =>
            {
                BackendOnline = true;
                if (statusResp != null)
                {
                    var st = statusResp.AutomationStatus;
                    IsGlobalPaused = st.GlobalPaused;
                    SchedulerStateText = st.GlobalPaused ? "Scheduler Paused" : st.SchedulerState;
                    TotalRoutinesCount = st.TotalRoutines;
                    EnabledRoutinesCount = st.EnabledRoutines;
                    DisabledRoutinesCount = st.DisabledRoutines;
                    ActiveRunsCount = st.ActiveRuns;
                    WaitingApprovalsCount = st.WaitingApprovals;
                    FailedRunsCount = st.FailedRuns;
                    QueuedTriggersCount = st.QueuedTriggers;
                    RecoveryRequiredCount = st.RecoveryRequiredCount;
                    LastSuccessfulExecutionText = string.IsNullOrWhiteSpace(st.LastSuccessfulExecution)
                        ? "Never"
                        : st.LastSuccessfulExecution!;
                    HostTimezoneText = st.HostTimezone;

                    SourceHealthItems.Clear();
                    foreach (var sh in st.SourceHealth) SourceHealthItems.Add(sh);

                    var notifFingerprint = string.Join("|", statusResp.Notifications.Select(n => $"{n.NotificationId}:{n.CreatedAt}"));
                    if (!string.Equals(notifFingerprint, _lastNotificationsFingerprint, StringComparison.Ordinal))
                    {
                        _lastNotificationsFingerprint = notifFingerprint;
                        Notifications.Clear();
                        foreach (var n in statusResp.Notifications) Notifications.Add(n);
                    }

                    if (!_preferencesLoadedOnce)
                    {
                        _preferencesLoadedOnce = true;
                        var p = statusResp.NotificationPreferences;
                        NotifyApprovals = p.NotifyApprovals;
                        NotifyFailures = p.NotifyFailures;
                        NotifyCompletions = p.NotifyCompletions;
                        QuietHoursEnabled = p.QuietHoursEnabled;
                        QuietStartHour = p.QuietStartHour;
                        QuietEndHour = p.QuietEndHour;
                        HideSensitiveOnLockScreen = p.HideSensitiveContentOnLockScreen;
                    }
                }

                string? prevId = SelectedRoutine?.RoutineId;
                var routinesFingerprint = string.Join("|", routines.Select(r => $"{r.RoutineId}:{r.UpdatedAt}:{r.State}:{r.Enabled}:{r.TotalRuns}"));
                if (!string.Equals(routinesFingerprint, _lastRoutinesFingerprint, StringComparison.Ordinal))
                {
                    _lastRoutinesFingerprint = routinesFingerprint;
                    Routines.Clear();
                    foreach (var r in routines) Routines.Add(r);
                }

                var approvalRuns = allRuns.Where(x => x.IsAwaitingApproval).ToList();
                var approvalsFingerprint = string.Join("|", approvalRuns.Select(r => $"{r.RunId}:{r.State}:{r.ApprovalId}"));
                if (!string.Equals(approvalsFingerprint, _lastApprovalsFingerprint, StringComparison.Ordinal))
                {
                    _lastApprovalsFingerprint = approvalsFingerprint;
                    PendingApprovals.Clear();
                    foreach (var run in approvalRuns) PendingApprovals.Add(run);
                }

                var nextSelection = !string.IsNullOrEmpty(prevId)
                    ? Routines.FirstOrDefault(r => r.RoutineId == prevId) ?? Routines.FirstOrDefault()
                    : Routines.FirstOrDefault();
                selectionChanged = !ReferenceEquals(SelectedRoutine, nextSelection);
                SelectedRoutine = nextSelection;
                selectedId = SelectedRoutine?.RoutineId;
            });

            if (!selectionChanged && !string.IsNullOrEmpty(selectedId))
            {
                await LoadSelectedRoutineHistoryAsync(selectedId, ct);
            }
        }

        private async Task LoadSelectedRoutineHistoryAsync(string routineId, CancellationToken ct = default)
        {
            if (!_ipcClient.IsConnected) return;
            var runs = await _ipcClient.GetRoutineRunsAsync(routineId, 30, ct);
            var events = await _ipcClient.GetRoutineEventsAsync(routineId, 0, ct);

            RunOnUi(() =>
            {
                SelectedRoutineRuns.Clear();
                foreach (var r in runs) SelectedRoutineRuns.Add(r);
                SelectedRoutineEvents.Clear();
                foreach (var ev in events) SelectedRoutineEvents.Add(ev);
            });
        }

        [RelayCommand]
        public void OpenAddDialog()
        {
            IsEditingRoutine = false;
            EditingRoutineId = null;
            NewName = string.Empty;
            NewDescription = string.Empty;
            NewObjectiveTemplate = "Summarize project status and save a verified Markdown report.";
            NewTriggerType = "CalendarDaily";
            NewDailyTime = "08:00";
            NewIntervalMinutes = 60;
            NewTimezone = "Local";
            NewMonitorDir = SonPaths.DataRoot;
            NewProcessFilter = "notepad.exe";
            NewAutonomyProfile = "assisted";
            NewMissedRunPolicy = "skip";
            NewOverlapPolicy = "skip";
            IsAddDialogOpen = true;
        }

        [RelayCommand]
        public void OpenEditDialog()
        {
            if (SelectedRoutine == null) return;
            IsEditingRoutine = true;
            EditingRoutineId = SelectedRoutine.RoutineId;
            NewName = SelectedRoutine.Name;
            NewDescription = SelectedRoutine.Description;
            NewObjectiveTemplate = SelectedRoutine.ObjectivePreview;
            NewTimezone = SelectedRoutine.Timezone;
            NewAutonomyProfile = SelectedRoutine.AutonomyProfile;
            NewMonitorDir = SelectedRoutine.AllowedRoots.FirstOrDefault() ?? SonPaths.DataRoot;

            if (SelectedRoutine.MissedRunPolicy.ValueKind == System.Text.Json.JsonValueKind.Object &&
                SelectedRoutine.MissedRunPolicy.TryGetProperty("policy", out var mp))
            {
                NewMissedRunPolicy = mp.GetString() ?? "skip";
            }
            if (SelectedRoutine.OverlapPolicy.ValueKind == System.Text.Json.JsonValueKind.Object &&
                SelectedRoutine.OverlapPolicy.TryGetProperty("policy", out var op))
            {
                NewOverlapPolicy = op.GetString() ?? "skip";
            }
            if (SelectedRoutine.Trigger.ValueKind == System.Text.Json.JsonValueKind.Object &&
                SelectedRoutine.Trigger.TryGetProperty("type", out var tp))
            {
                NewTriggerType = (tp.GetString() ?? "manual") switch
                {
                    "calendar" => "CalendarDaily",
                    "interval" => "Interval",
                    "one_time" => "OneTime",
                    "filesystem" => "Filesystem",
                    "process_exit" => "ProcessExit",
                    "condition" => "Condition",
                    _ => "Manual"
                };
                if (SelectedRoutine.Trigger.TryGetProperty("time_hhmm", out var hhmm) && !string.IsNullOrWhiteSpace(hhmm.GetString()))
                {
                    NewDailyTime = hhmm.GetString()!;
                }
                if (SelectedRoutine.Trigger.TryGetProperty("every_minutes", out var mins) && mins.TryGetInt32(out int mVal))
                {
                    NewIntervalMinutes = mVal;
                }
                if (SelectedRoutine.Trigger.TryGetProperty("process_name", out var proc) && !string.IsNullOrWhiteSpace(proc.GetString()))
                {
                    NewProcessFilter = proc.GetString()!;
                }
            }
            IsAddDialogOpen = true;
        }

        [RelayCommand]
        public void CloseAddDialog()
        {
            IsAddDialogOpen = false;
        }

        /// <summary>Creates a new routine or patches an existing routine from the editor dialog fields.</summary>
        [RelayCommand]
        public async Task SaveRoutineAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                StatusMessage = "Backend offline — cannot save routine.";
                return;
            }
            if (string.IsNullOrWhiteSpace(NewName))
            {
                StatusMessage = "Please enter a routine name.";
                return;
            }

            IsBusy = true;
            try
            {
                object triggerObj = BuildTriggerPayload();
                object missedObj = NewMissedRunPolicy switch
                {
                    "run_once_after_restart" => new { policy = "run_once_after_restart" },
                    "bounded_catch_up" => new { policy = "bounded_catch_up", max_catchup = 3 },
                    _ => new { policy = "skip" }
                };
                object overlapObj = NewOverlapPolicy switch
                {
                    "coalesce" => new { policy = "coalesce" },
                    "bounded_queue" => new { policy = "bounded_queue", max_queued = 2 },
                    _ => new { policy = "skip" }
                };

                var template = new
                {
                    objective_template = string.IsNullOrWhiteSpace(NewObjectiveTemplate)
                        ? NewDescription.Trim()
                        : NewObjectiveTemplate.Trim(),
                    auto_execute = true
                };

                var roots = string.IsNullOrWhiteSpace(NewMonitorDir)
                    ? Array.Empty<string>()
                    : new[] { NewMonitorDir.Trim() };

                BackgroundRoutineDto? saved;
                if (IsEditingRoutine && !string.IsNullOrEmpty(EditingRoutineId))
                {
                    saved = await _ipcClient.UpdateBackgroundRoutineAsync(EditingRoutineId, new
                    {
                        name = NewName.Trim(),
                        description = NewDescription.Trim(),
                        trigger = triggerObj,
                        workflow_template = template,
                        allowed_roots = roots,
                        autonomy_profile = NewAutonomyProfile,
                        timezone = string.IsNullOrWhiteSpace(NewTimezone) ? "Local" : NewTimezone.Trim(),
                        missed_run_policy = missedObj,
                        overlap_policy = overlapObj
                    });
                }
                else
                {
                    saved = await _ipcClient.CreateBackgroundRoutineAsync(new
                    {
                        name = NewName.Trim(),
                        description = string.IsNullOrWhiteSpace(NewDescription) ? NewName.Trim() : NewDescription.Trim(),
                        enabled = true,
                        trigger = triggerObj,
                        workflow_template = template,
                        allowed_roots = roots,
                        autonomy_profile = NewAutonomyProfile,
                        timezone = string.IsNullOrWhiteSpace(NewTimezone) ? "Local" : NewTimezone.Trim(),
                        missed_run_policy = missedObj,
                        overlap_policy = overlapObj
                    });
                }

                if (saved != null)
                {
                    IsAddDialogOpen = false;
                    StatusMessage = $"Saved routine '{saved.Name}' (v{saved.Version}).";
                    await RefreshCenterAsync();
                    SelectedRoutine = Routines.FirstOrDefault(r => r.RoutineId == saved.RoutineId);
                }
                else
                {
                    StatusMessage = "Routine save failed validation or policy check.";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        /// <summary>Builds the JSON-serializable trigger object matching the selected <see cref="NewTriggerType"/>.</summary>
        private object BuildTriggerPayload()
        {
            int hour = 8;
            int min = 0;
            var parts = NewDailyTime.Split(':');
            if (parts.Length == 2 && int.TryParse(parts[0], out int h) && int.TryParse(parts[1], out int m))
            {
                hour = Math.Clamp(h, 0, 23);
                min = Math.Clamp(m, 0, 59);
            }

            return NewTriggerType switch
            {
                "Interval" => new { type = "interval", every_minutes = Math.Max(1, NewIntervalMinutes) },
                "OneTime" => new { type = "one_time", run_at_utc = DateTime.UtcNow.AddMinutes(Math.Max(1, NewIntervalMinutes)).ToString("O") },
                "Filesystem" => new
                {
                    type = "filesystem",
                    root_dir = string.IsNullOrWhiteSpace(NewMonitorDir) ? SonPaths.DataRoot : NewMonitorDir.Trim(),
                    events = new[] { "created", "modified" },
                    extension_filters = new[] { ".md", ".txt" },
                    debounce_ms = 500
                },
                "ProcessExit" => new
                {
                    type = "process",
                    process_names = new[] { string.IsNullOrWhiteSpace(NewProcessFilter) ? "notepad.exe" : NewProcessFilter.Trim() },
                    events = new[] { "stopped", "crashed" }
                },
                "Condition" => new
                {
                    type = "condition",
                    rule = new { kind = "app_not_running", process_name = string.IsNullOrWhiteSpace(NewProcessFilter) ? "notepad.exe" : NewProcessFilter.Trim() }
                },
                "Manual" => new { type = "manual" },
                _ => new { type = "calendar", hour, minute = min, weekdays = Array.Empty<int>() }
            };
        }

        [RelayCommand]
        public async Task EnableSelectedRoutineAsync()
        {
            if (SelectedRoutine == null) return;
            await ApplyLifecycleAsync("routine.enable", SelectedRoutine.RoutineId, "Enabled");
        }

        [RelayCommand]
        public async Task DisableSelectedRoutineAsync()
        {
            if (SelectedRoutine == null) return;
            await ApplyLifecycleAsync("routine.disable", SelectedRoutine.RoutineId, "Disabled");
        }

        [RelayCommand]
        public async Task PauseSelectedRoutineAsync()
        {
            if (SelectedRoutine == null) return;
            await ApplyLifecycleAsync("routine.pause", SelectedRoutine.RoutineId, "Paused");
        }

        [RelayCommand]
        public async Task ResumeSelectedRoutineAsync()
        {
            if (SelectedRoutine == null) return;
            await ApplyLifecycleAsync("routine.resume", SelectedRoutine.RoutineId, "Resumed");
        }

        private async Task ApplyLifecycleAsync(string action, string routineId, string verb)
        {
            if (!_ipcClient.IsConnected) return;
            var updated = await _ipcClient.SetRoutineLifecycleAsync(routineId, action);
            if (updated != null)
            {
                StatusMessage = $"{verb} routine '{updated.Name}'.";
                await RefreshCenterAsync();
            }
        }

        [RelayCommand]
        public async Task DuplicateSelectedRoutineAsync()
        {
            if (SelectedRoutine == null || !_ipcClient.IsConnected) return;
            var dup = await _ipcClient.DuplicateRoutineAsync(SelectedRoutine.RoutineId);
            if (dup != null)
            {
                StatusMessage = $"Duplicated routine as '{dup.Name}' (disabled until reviewed).";
                await RefreshCenterAsync();
            }
        }

        /// <summary>Prompts for confirmation and deletes the currently selected background routine.</summary>
        [RelayCommand]
        public async Task DeleteSelectedRoutineAsync()
        {
            if (SelectedRoutine == null || !_ipcClient.IsConnected) return;
            string name = SelectedRoutine.Name;
            if (_confirmationService != null)
            {
                bool confirmed = await _confirmationService.ConfirmAsync(
                    "Delete Routine",
                    $"Delete scheduled routine '{name}' and stop future triggers?",
                    "Delete Routine",
                    isDanger: true);
                if (!confirmed) return;
            }
            bool ok = await _ipcClient.DeleteBackgroundRoutineAsync(SelectedRoutine.RoutineId);
            if (ok)
            {
                StatusMessage = $"Deleted routine '{name}'.";
                await RefreshCenterAsync();
            }
        }

        [RelayCommand]
        public async Task RunRoutineNowAsync()
        {
            if (SelectedRoutine == null || !_ipcClient.IsConnected) return;
            IsBusy = true;
            try
            {
                StatusMessage = $"Dispatching '{SelectedRoutine.Name}' through V4 WorkflowEngine...";
                var run = await _ipcClient.RunRoutineNowAsync(SelectedRoutine.RoutineId, wait: true);
                StatusMessage = run != null
                    ? $"Routine run {run.RunId} finished in state '{run.State}'."
                    : "Manual routine execution failed or rejected.";
                await RefreshCenterAsync();
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task PauseAllAutomationAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var st = await _ipcClient.GlobalAutomationControlAsync("automation.pause_all");
            if (st != null)
            {
                StatusMessage = "ALL automatic background launches paused by user.";
                await RefreshCenterAsync();
            }
        }

        [RelayCommand]
        public async Task ResumeAllAutomationAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var st = await _ipcClient.GlobalAutomationControlAsync("automation.resume_all");
            if (st != null)
            {
                StatusMessage = "Automation scheduler resumed.";
                await RefreshCenterAsync();
            }
        }

        [RelayCommand]
        public async Task StopActiveRunsAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var st = await _ipcClient.GlobalAutomationControlAsync("automation.stop_active");
            if (st != null)
            {
                StatusMessage = "Stopped active routine executions safely.";
                await RefreshCenterAsync();
            }
        }

        [RelayCommand]
        public async Task ApproveRoutineRunAsync(RoutineRunDto? run)
        {
            if (run == null || string.IsNullOrEmpty(run.ApprovalId) || !_ipcClient.IsConnected) return;
            IsBusy = true;
            try
            {
                var updated = await _ipcClient.ApproveRoutineRunAsync(run.RoutineId, run.RunId, run.ApprovalId);
                StatusMessage = updated != null
                    ? $"Approved run {updated.RunId} -> {updated.State}."
                    : "Approval rejected or mismatched.";
                await RefreshCenterAsync();
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task RejectRoutineRunAsync(RoutineRunDto? run)
        {
            if (run == null || string.IsNullOrEmpty(run.ApprovalId) || !_ipcClient.IsConnected) return;
            IsBusy = true;
            try
            {
                var updated = await _ipcClient.RejectRoutineRunAsync(run.RoutineId, run.RunId, run.ApprovalId, "Declined from WPF Automation Center");
                StatusMessage = updated != null
                    ? $"Rejected run {updated.RunId} -> {updated.State}."
                    : "Rejection failed.";
                await RefreshCenterAsync();
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task SaveNotificationPreferencesAsync()
        {
            if (!_ipcClient.IsConnected) return;
            bool ok = await _ipcClient.SetNotificationPreferencesAsync(new NotificationPreferencesDto
            {
                NotifyApprovals = NotifyApprovals,
                NotifyFailures = NotifyFailures,
                NotifyCompletions = NotifyCompletions,
                QuietHoursEnabled = QuietHoursEnabled,
                QuietStartHour = QuietStartHour,
                QuietEndHour = QuietEndHour,
                HideSensitiveContentOnLockScreen = HideSensitiveOnLockScreen
            });
            StatusMessage = ok
                ? "Notification preferences and quiet hours saved."
                : "Failed updating notification preferences.";
        }

        [RelayCommand]
        public void ToggleStartAtLogin()
        {
            var (ok, msg) = StartupManager.SetStartAtLogin(StartAtLoginEnabled);
            if (!ok)
            {
                StartAtLoginEnabled = StartupManager.IsStartAtLoginEnabled();
            }
            StatusMessage = msg;
        }

        [RelayCommand]
        public async Task CreateNaturalRoutineAsync()
        {
            if (string.IsNullOrWhiteSpace(NaturalRoutinePrompt)) return;
            if (!_ipcClient.IsConnected)
            {
                StatusMessage = "Connect the SON Rust backend before creating an AI routine.";
                return;
            }
            string reqText = NaturalRoutinePrompt.Trim();
            IsBusy = true;
            StatusMessage = "Scheduling durable background routine with AI...";
            try
            {
                string prompt = $"Create and enable a durable scheduled routine using schedule_routine for: {reqText}";
                var chat = await _ipcClient.SendChatV5Async(prompt, null, "automation", null, null, false);
                NaturalRoutinePrompt = string.Empty;
                StatusMessage = chat != null && !string.IsNullOrWhiteSpace(chat.Response)
                    ? chat.Response
                    : (chat?.Error ?? "Routine request processed.");
                await RefreshCenterAsync();
            }
            catch (Exception ex)
            {
                StatusMessage = $"AI routine error: {ex.Message}";
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public void OpenSecurityPermissions()
        {
            _navigationService?.NavigateTo(NavigationPage.Security);
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
