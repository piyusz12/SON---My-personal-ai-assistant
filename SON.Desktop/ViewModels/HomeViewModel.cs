// SON.Desktop/ViewModels/HomeViewModel.cs — SON V4.6 Central Dashboard & Overview ViewModel
//
// Architectural role in SON.Desktop:
//   - Powers the Home landing page: greeting, quick-prompt hero bar (forwards directly into ChatViewModel),
//     live CPU/RAM/GPU/VRAM telemetry, active workflow/routine/approval counters, and recent activity cards.
//   - Lifecycle-aware: starts adaptive-interval telemetry polling in OnNavigatedTo and cancels it in OnNavigatedFrom.
using System;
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
    /// Lightweight summary item displayed in the Home "Recent Activity" feed with click-through navigation.
    /// </summary>
    public class HomeActivityItem
    {
        public string Kind { get; set; } = string.Empty;
        public string Title { get; set; } = string.Empty;
        public string Detail { get; set; } = string.Empty;
        public string Status { get; set; } = string.Empty;
        public NavigationPage TargetPage { get; set; } = NavigationPage.Home;
    }

    /// <summary>
    /// ViewModel for the Home dashboard aggregating hardware telemetry, health status, active work, and quick actions.
    /// </summary>
    public partial class HomeViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly INavigationService _navigationService;
        private CancellationTokenSource? _telemetryCts;

        [ObservableProperty]
        private string greetingTitle = BuildTimeGreeting();

        [ObservableProperty]
        private string greetingSubheadline = "What would you like to work on?";

        [ObservableProperty]
        private string activeAvatarId = "monogram";

        [ObservableProperty]
        private string runtimeStatusLabel = "Initializing";

        [ObservableProperty]
        private string runtimeStatusTone = "Info";

        [ObservableProperty]
        private string connectionStatus = "Connecting...";

        [ObservableProperty]
        private bool isConnected = false;

        [ObservableProperty]
        private string activeUser = "Owner";

        [ObservableProperty]
        private string activeAssistantName = "Assistant";

        [ObservableProperty]
        private string activeOperatingModeLabel = "Local Only";

        [ObservableProperty]
        private string activeModel = "Unavailable";

        [ObservableProperty]
        private string runtimeModeText = "Unavailable";

        [ObservableProperty]
        private string systemHealthText = "Unavailable";

        [ObservableProperty]
        private string resourcePressureText = "Unavailable";

        [ObservableProperty]
        private string lastInteractionText = "None in current session";

        [ObservableProperty]
        private double cpuPercent = 0;

        [ObservableProperty]
        private string cpuDisplayText = "Unavailable";

        [ObservableProperty]
        private double ramPercent = 0;

        [ObservableProperty]
        private string ramUsageText = "Unavailable";

        [ObservableProperty]
        private double gpuPercent = 0;

        [ObservableProperty]
        private double vramPercent = 0;

        [ObservableProperty]
        private string vramUsageText = "Unavailable";

        [ObservableProperty]
        private string uptimeText = "0m";

        [ObservableProperty]
        private int runningWorkflowsCount = 0;

        [ObservableProperty]
        private int pendingApprovalsCount = 0;

        [ObservableProperty]
        private int activeRoutinesCount = 0;

        [ObservableProperty]
        private string heroPromptText = string.Empty;

        public ObservableCollection<HomeActivityItem> RecentActivity { get; } = new();

        private readonly DateTime _sessionStart = DateTime.Now;

        public HomeViewModel(IIpcClient ipcClient, INavigationService navigationService)
        {
            _ipcClient = ipcClient;
            _navigationService = navigationService;
            _ipcClient.ConnectionChanged += OnConnectionChanged;
            _ipcClient.ActiveModelChanged += (_, model) =>
            {
                if (!string.IsNullOrWhiteSpace(model))
                {
                    RunOnUi(() => ActiveModel = model);
                }
            };
        }

        /// <summary>Synchronizes the greeting and assistant identity immediately when profiles or privacy settings change.</summary>
        public void SyncProfileIdentity(ProfileRecordDto rec)
        {
            RunOnUi(() =>
            {
                ActiveUser = string.IsNullOrWhiteSpace(rec.OwnerDisplayName) ? "Owner" : rec.OwnerDisplayName;
                ActiveAssistantName = string.IsNullOrWhiteSpace(rec.Identity.Name) ? "Assistant" : rec.Identity.Name;
                ActiveAvatarId = rec.Identity.Avatar ?? "monogram";
                ActiveOperatingModeLabel = rec.OperatingMode switch
                {
                    "cloud_powered" => "Cloud Powered",
                    "hybrid" => "Hybrid",
                    _ => "Local Only"
                };
                GreetingTitle = $"{BuildTimeGreeting()}, {ActiveUser}";
                GreetingSubheadline = $"{ActiveAssistantName} is ready — what would you like to work on?";
            });
        }

        private static string BuildTimeGreeting()
        {
            int hour = DateTime.Now.Hour;
            if (hour < 12) return "Good morning";
            if (hour < 18) return "Good afternoon";
            return "Good evening";
        }

        private void OnConnectionChanged(object? sender, bool connected)
        {
            UiThread.Run(() =>
            {
                IsConnected = connected;
                ConnectionStatus = connected ? "Connected" : "Disconnected";
                if (connected && !string.IsNullOrEmpty(_ipcClient.ActiveModel))
                {
                    ActiveModel = _ipcClient.ActiveModel;
                }
                else if (!connected)
                {
                    MarkUnavailableState();
                }
            });
        }

        private void MarkUnavailableState()
        {
            SystemHealthText = "Unavailable";
            RuntimeModeText = "Unavailable";
            ResourcePressureText = "Unavailable";
            CpuDisplayText = "Unavailable";
            RamUsageText = "Unavailable";
            VramUsageText = "Unavailable";
        }

        /// <summary>Starts dashboard refresh and adaptive telemetry polling when Home becomes visible.</summary>
        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            GreetingTitle = BuildTimeGreeting();
            IsConnected = _ipcClient.IsConnected;
            ConnectionStatus = IsConnected ? "Connected" : "Disconnected";
            if (!string.IsNullOrEmpty(_ipcClient.ActiveModel))
            {
                ActiveModel = _ipcClient.ActiveModel;
            }
            if (!IsConnected)
            {
                MarkUnavailableState();
            }
            _ = RefreshDashboardOnceAsync(CancellationToken.None);
            StartTelemetryPolling();
        }

        /// <summary>Stops the background telemetry polling loop when leaving the Home page.</summary>
        public override void OnNavigatedFrom()
        {
            base.OnNavigatedFrom();
            _telemetryCts?.Cancel();
            _telemetryCts?.Dispose();
            _telemetryCts = null;
        }

        /// <summary>
        /// Polls backend telemetry at the interval recommended by the Adaptive Resource Governor (2s–15s, or 6s minimized).
        /// </summary>
        private void StartTelemetryPolling()
        {
            _telemetryCts?.Cancel();
            _telemetryCts?.Dispose();
            _telemetryCts = new CancellationTokenSource();
            var token = _telemetryCts.Token;

            _ = Task.Run(async () =>
            {
                int nextDelayMs = 4000;
                while (!token.IsCancellationRequested)
                {
                    try
                    {
                        bool isMinimized = false;
                        if (Application.Current?.Dispatcher != null)
                        {
                            isMinimized = await Application.Current.Dispatcher.InvokeAsync(
                                () => Application.Current?.MainWindow?.WindowState == WindowState.Minimized);
                        }

                        if (!isMinimized && _ipcClient.IsConnected)
                        {
                            var telemetry = await _ipcClient.GetTelemetryAsync(token);
                            if (telemetry != null)
                            {
                                nextDelayMs = Math.Clamp(telemetry.TelemetryIntervalMs, 2000, 15000);
                            }
                            await RefreshDashboardOnceAsync(token, telemetry);
                        }

                        await Task.Delay(isMinimized ? 6000 : nextDelayMs, token);
                    }
                    catch (OperationCanceledException) { break; }
                    catch { }
                }
            }, token);
        }

        /// <summary>
        /// Queries telemetry, health, workflows, automation status, and pending approvals concurrently and updates UI bindings.
        /// </summary>
        public async Task RefreshDashboardOnceAsync(CancellationToken ct = default, HardwareTelemetryResult? existingTelemetry = null)
        {
            if (!_ipcClient.IsConnected)
            {
                RunOnUi(MarkUnavailableState);
                return;
            }

            var telemetryTask = existingTelemetry != null
                ? Task.FromResult<HardwareTelemetryResult?>(existingTelemetry)
                : _ipcClient.GetTelemetryAsync(ct);
            var healthTask = _ipcClient.GetSystemHealthAsync(ct);
            var workflowsTask = _ipcClient.ListWorkflowsAsync(null, 8, ct);
            var autoTask = _ipcClient.GetAutomationCenterStatusAsync(ct);
            var approvalsTask = _ipcClient.GetPendingApprovalsAsync(ct);
            var profileTask = _ipcClient.GetActiveProfileAsync(ct);

            await Task.WhenAll(telemetryTask, healthTask, workflowsTask, autoTask, approvalsTask, profileTask);

            var profileRec = profileTask.Result;
            if (profileRec != null)
            {
                RunOnUi(() =>
                {
                    ActiveUser = profileRec.OwnerDisplayName;
                    ActiveAssistantName = profileRec.Identity.Name;
                    ActiveAvatarId = profileRec.Identity.Avatar ?? "monogram";
                    ActiveOperatingModeLabel = profileRec.OperatingMode switch
                    {
                        "cloud_powered" => "Cloud Powered",
                        "hybrid" => "Hybrid",
                        _ => "Local Only"
                    };
                    GreetingTitle = $"{BuildTimeGreeting()}, {ActiveUser}";
                    GreetingSubheadline = $"{ActiveAssistantName} is ready — what would you like to work on?";
                });
            }

            var telemetry = telemetryTask.Result;
            var health = healthTask.Result;
            var workflows = workflowsTask.Result;
            var autoStatus = autoTask.Result;
            var approvals = approvalsTask.Result;

            RunOnUi(() =>
            {
                if (telemetry != null)
                {
                    UpdateTelemetry(telemetry);
                }

                if (health != null)
                {
                    SystemHealthText = health.OverallStatus;
                    RuntimeModeText = health.Limits.EffectiveMode;
                    ResourcePressureText = health.Limits.PressureState;
                    RunningWorkflowsCount = health.ActiveWorkflows;

                    bool ollamaDown = health.HealthSnapshot.Components.TryGetValue("ollama", out var ol) && !ol.Liveness;
                    if (!IsConnected)
                    {
                        RuntimeStatusLabel = "Provider disconnected";
                        RuntimeStatusTone = "Error";
                    }
                    else if (health.ActiveWorkflows > 0)
                    {
                        RuntimeStatusLabel = "Working";
                        RuntimeStatusTone = "Info";
                    }
                    else if (ollamaDown && string.Equals(ActiveOperatingModeLabel, "Local Only", StringComparison.OrdinalIgnoreCase))
                    {
                        RuntimeStatusLabel = "Local model unavailable";
                        RuntimeStatusTone = "Warning";
                    }
                    else if (string.Equals(health.OverallStatus, "error", StringComparison.OrdinalIgnoreCase))
                    {
                        RuntimeStatusLabel = "Error";
                        RuntimeStatusTone = "Error";
                    }
                    else
                    {
                        RuntimeStatusLabel = "Ready";
                        RuntimeStatusTone = "Success";
                    }
                }

                if (autoStatus != null)
                {
                    ActiveRoutinesCount = autoStatus.AutomationStatus.EnabledRoutines;
                    if (!string.IsNullOrWhiteSpace(autoStatus.AutomationStatus.LastSuccessfulExecution))
                    {
                        LastInteractionText = autoStatus.AutomationStatus.LastSuccessfulExecution!;
                    }
                }

                int wfPending = workflows?.Workflows.Sum(w => w.PendingApprovals) ?? 0;
                PendingApprovalsCount = (approvals?.Count ?? 0) + wfPending + (autoStatus?.AutomationStatus.WaitingApprovals ?? 0);

                RecentActivity.Clear();
                if (workflows != null)
                {
                    foreach (var w in workflows.Workflows.Take(4))
                    {
                        RecentActivity.Add(new HomeActivityItem
                        {
                            Kind = "Workflow",
                            Title = w.Workflow.Objective,
                            Detail = w.Progress.DisplayProgressText,
                            Status = w.Workflow.State,
                            TargetPage = NavigationPage.Workflows
                        });
                    }
                }
                if (autoStatus != null)
                {
                    foreach (var n in autoStatus.Notifications.Take(4))
                    {
                        RecentActivity.Add(new HomeActivityItem
                        {
                            Kind = "Automation",
                            Title = n.Title,
                            Detail = n.Message,
                            Status = n.Severity,
                            TargetPage = NavigationPage.Automation
                        });
                    }
                }
            });
        }

        private void UpdateTelemetry(HardwareTelemetryResult t)
        {
            CpuPercent = Math.Round(t.CpuPercent, 1);
            CpuDisplayText = $"{CpuPercent:F1}%";

            if (t.RamTotalBytes > 0)
            {
                RamPercent = Math.Round((double)t.RamUsedBytes / t.RamTotalBytes * 100, 1);
                RamUsageText = $"{t.RamUsedGb:F1} / {t.RamTotalGb:F1} GB ({RamPercent:F0}%)";
            }
            else
            {
                RamPercent = 0;
                RamUsageText = "Unavailable";
            }

            GpuPercent = Math.Round(t.GpuPercent, 1);
            if (t.VramTotalBytes > 0)
            {
                VramPercent = Math.Round((double)t.VramUsedBytes / t.VramTotalBytes * 100, 1);
                VramUsageText = $"{t.VramUsedGb:F1} / {t.VramTotalGb:F1} GB ({VramPercent:F0}%)";
            }
            else
            {
                VramPercent = 0;
                VramUsageText = "Unavailable";
            }

            if (!string.IsNullOrEmpty(t.ModelName))
            {
                ActiveModel = t.ModelName;
            }
            if (!string.IsNullOrEmpty(t.EffectiveMode))
            {
                RuntimeModeText = t.EffectiveMode;
            }
            if (!string.IsNullOrEmpty(t.PressureState))
            {
                ResourcePressureText = t.PressureState;
            }

            var elapsed = DateTime.Now - _sessionStart;
            UptimeText = elapsed.TotalHours >= 1
                ? $"{(int)elapsed.TotalHours}h {elapsed.Minutes:D2}m"
                : $"{elapsed.Minutes}m {elapsed.Seconds:D2}s";
        }

        [RelayCommand]
        private void NavigateToChat() => _navigationService.NavigateTo(NavigationPage.Chat);

        [RelayCommand]
        private void StartNewChat()
        {
            _navigationService.NavigateTo(NavigationPage.Chat);
            if (_navigationService.CurrentViewModel is ChatViewModel chatVm)
            {
                chatVm.NewConversationCommand.Execute(null);
            }
        }

        [RelayCommand]
        private void NavigateToVoice() => _navigationService.NavigateTo(NavigationPage.Voice);

        [RelayCommand]
        private void NavigateToMemory() => _navigationService.NavigateTo(NavigationPage.Memory);

        [RelayCommand]
        private void NavigateToBrowser() => _navigationService.NavigateTo(NavigationPage.BrowserSessions);

        [RelayCommand]
        private void NavigateToIdentity() => _navigationService.NavigateTo(NavigationPage.AssistantIdentity);

        [RelayCommand]
        private void NavigateToProviders() => _navigationService.NavigateTo(NavigationPage.Providers);

        [RelayCommand]
        private void NavigateToWorkflows() => _navigationService.NavigateTo(NavigationPage.Workflows);

        [RelayCommand]
        private void NavigateToComputerUse() => _navigationService.NavigateTo(NavigationPage.ComputerUse);

        [RelayCommand]
        private void NavigateToAutomation() => _navigationService.NavigateTo(NavigationPage.Automation);

        [RelayCommand]
        private void NavigateToSecurity() => _navigationService.NavigateTo(NavigationPage.Security);

        [RelayCommand]
        private void NavigateToSystemHealth() => _navigationService.NavigateTo(NavigationPage.SystemHealth);

        [RelayCommand]
        private void OpenActivityItem(HomeActivityItem? item)
        {
            if (item != null)
            {
                _navigationService.NavigateTo(item.TargetPage);
            }
        }

        /// <summary>
        /// Navigates to Chat and immediately submits the hero prompt if non-empty.
        /// </summary>
        [RelayCommand]
        private void SubmitHeroPrompt()
        {
            if (string.IsNullOrWhiteSpace(HeroPromptText))
            {
                _navigationService.NavigateTo(NavigationPage.Chat);
                return;
            }

            string prompt = HeroPromptText;
            HeroPromptText = string.Empty;
            LastInteractionText = DateTime.Now.ToString("HH:mm:ss");

            _navigationService.NavigateTo(NavigationPage.Chat);
            if (_navigationService.CurrentViewModel is ChatViewModel chatVm)
            {
                chatVm.InputText = prompt;
                if (chatVm.SendMessageCommand.CanExecute(null))
                {
                    chatVm.SendMessageCommand.Execute(null);
                }
            }
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
