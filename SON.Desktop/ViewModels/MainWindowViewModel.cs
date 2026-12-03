// SON.Desktop/ViewModels/MainWindowViewModel.cs — Unified V4.6 Three-Zone Shell ViewModel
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
    public partial class MainWindowViewModel : ViewModelBase
    {
        private readonly INavigationService _navigationService;
        private readonly IIpcClient _ipcClient;
        private readonly IBackendProcessManager _backendProcessManager;
        private readonly IThemeService? _themeService;
        private readonly NotificationCenterService? _notificationCenter;
        private readonly ConfirmationService? _confirmationService;

        private CancellationTokenSource? _shellMonitorCts;

        [ObservableProperty]
        private string windowTitle = "SON Desktop — Personal AI Workspace";

        [ObservableProperty]
        private NavigationPage activePage = NavigationPage.Home;

        [ObservableProperty]
        private string activePageTitle = "Home";

        [ObservableProperty]
        private string activePageSubtitle = "Central overview, active work, and local system status";

        [ObservableProperty]
        private ObservableObject? currentView;

        [ObservableProperty]
        private string connectionStatus = "Connecting...";

        [ObservableProperty]
        private bool isConnected = false;

        [ObservableProperty]
        private string activeUser = "Primary Owner";

        [ObservableProperty]
        private string activeModel = "Unavailable";

        [ObservableProperty]
        private string runtimeModeLabel = "Auto";

        [ObservableProperty]
        private string systemHealthLabel = "Checking";

        [ObservableProperty]
        private string contextCpuText = "Unavailable";

        [ObservableProperty]
        private string contextRamText = "Unavailable";

        [ObservableProperty]
        private string contextVramText = "Unavailable";

        [ObservableProperty]
        private string contextSummaryNote = "Local Named Pipe IPC · Zero-Trust PolicyEngine active";

        [ObservableProperty]
        private string statusMessage = "SON Desktop Ready";

        [ObservableProperty]
        private bool isSidebarCollapsed = false;

        [ObservableProperty]
        private bool isContextPanelOpen = false;

        [ObservableProperty]
        private bool isNotificationDrawerOpen = false;

        [ObservableProperty]
        private bool isCommandPaletteOpen = false;

        [ObservableProperty]
        private string commandPaletteSearch = string.Empty;

        [ObservableProperty]
        private bool isPrivacyPopupOpen = false;

        [ObservableProperty]
        private int unreadNotificationCount = 0;

        [ObservableProperty]
        private int pendingApprovalBadgeCount = 0;

        public NotificationCenterService? NotificationCenter => _notificationCenter;
        public ConfirmationService? Confirmation => _confirmationService;

        public ObservableCollection<CommandPaletteItem> AllCommands { get; } = new();
        public ObservableCollection<CommandPaletteItem> FilteredCommands { get; } = new();

        private const int MaxAutoRestartAttempts = 3;
        private int _unexpectedExitCount;
        private DateTime _lastUnexpectedExitUtc = DateTime.MinValue;

        public MainWindowViewModel(
            INavigationService navigationService,
            IIpcClient ipcClient,
            IBackendProcessManager backendProcessManager,
            IThemeService? themeService = null,
            NotificationCenterService? notificationCenter = null,
            ConfirmationService? confirmationService = null)
        {
            _navigationService = navigationService;
            _ipcClient = ipcClient;
            _backendProcessManager = backendProcessManager;
            _themeService = themeService;
            _notificationCenter = notificationCenter;
            _confirmationService = confirmationService;

            if (_themeService != null)
            {
                isSidebarCollapsed = _themeService.SidebarCollapsed;
            }

            if (_notificationCenter != null)
            {
                _notificationCenter.PropertyChanged += (_, e) =>
                {
                    if (e.PropertyName == nameof(NotificationCenterService.UnreadCount))
                        UnreadNotificationCount = _notificationCenter.UnreadCount;
                    else if (e.PropertyName == nameof(NotificationCenterService.PendingApprovalCount))
                        PendingApprovalBadgeCount = _notificationCenter.PendingApprovalCount;
                };
            }

            _navigationService.Navigated += (_, page) =>
            {
                ActivePage = page;
                CurrentView = _navigationService.CurrentViewModel;
                UpdatePageMetadata(page);
            };

            _ipcClient.ConnectionChanged += (_, connected) =>
            {
                RunOnUi(() =>
                {
                    IsConnected = connected;
                    ConnectionStatus = connected ? "Online" : "Offline";
                    StatusMessage = connected ? "Connected to SON Rust Orchestrator" : "Searching for SON backend service...";
                    if (connected && !string.IsNullOrEmpty(_ipcClient.ActiveModel))
                    {
                        ActiveModel = _ipcClient.ActiveModel;
                    }
                    else if (!connected)
                    {
                        SystemHealthLabel = "Offline";
                        ContextCpuText = "Unavailable";
                        ContextRamText = "Unavailable";
                        ContextVramText = "Unavailable";
                    }
                });
            };

            _backendProcessManager.BackendExited += (_, exitCode) =>
            {
                _ = HandleUnexpectedBackendExitAsync(exitCode);
            };

            InitializeCommandPaletteItems();
        }

        private void UpdatePageMetadata(NavigationPage page)
        {
            (ActivePageTitle, ActivePageSubtitle) = page switch
            {
                NavigationPage.Home => ("Home", "Assistant status, quick actions, active work, and live resource snapshot"),
                NavigationPage.Chat => ("Chat", "Local conversation workspace with tool transparency and code blocks"),
                NavigationPage.Voice => ("Voice", "Hands-free local WASAPI speech recognition and neural playback"),
                NavigationPage.Memory => ("Memory", "Persistent structured SQLite knowledge and recalled facts"),
                NavigationPage.Workflows => ("Workflows", "Durable multi-step execution plans, approvals, and recovery"),
                NavigationPage.ComputerUse => ("Computer Use", "Windows application inspection, UI Automation, and window capture"),
                NavigationPage.BrowserSessions => ("Browser Sessions", "Isolated Chromium CDP sessions, tabs, and guarded page observation"),
                NavigationPage.Automation => ("Automation Center", "Scheduled background routines, triggers, run history, and global pause controls"),
                NavigationPage.Vision => ("Vision", "On-demand screen analysis, offline OCR, and camera privacy lock"),
                NavigationPage.SystemHealth => ("System Health", "19-component subsystem readiness, circuit breakers, and diagnostic bundles"),
                NavigationPage.ActivityAndAudit => ("Activity & Audit", "Centralized notifications, approval cards, and security audit feed"),
                NavigationPage.Settings => ("Settings", "Appearance, runtime preferences, storage, privacy, and diagnostics"),
                NavigationPage.Models => ("Models", "Local Ollama model catalog, RTX 4060 VRAM residency, and inference modes"),
                NavigationPage.Security => ("Security", "Zero-Trust PolicyEngine, ApprovalManager, and tamper-resistant audit logs"),
                NavigationPage.Files => ("Files", "Inspect and summarize project files locally"),
                NavigationPage.Code => ("Code Studio", "Local source review and policy-gated commands"),
                NavigationPage.Tasks => ("Agent Tasks", "Quick task execution view"),
                _ => ("SON Desktop", "Personal AI Workspace")
            };
        }

        private async Task HandleUnexpectedBackendExitAsync(int exitCode)
        {
            if (DateTime.UtcNow - _lastUnexpectedExitUtc > TimeSpan.FromMinutes(2))
            {
                _unexpectedExitCount = 0;
            }
            _lastUnexpectedExitUtc = DateTime.UtcNow;
            _unexpectedExitCount++;

            if (exitCode == 2)
            {
                ConnectionStatus = "Config Error";
                StatusMessage = "SON backend exited with configuration error (code 2). Check settings or logs.";
                _notificationCenter?.Push($"exit_cfg_{DateTimeOffset.UtcNow.ToUnixTimeSeconds()}", "Recovery", "Error",
                    "Backend Configuration Error", StatusMessage, false, NavigationPage.SystemHealth);
                return;
            }

            if (_unexpectedExitCount > MaxAutoRestartAttempts)
            {
                ConnectionStatus = "Recovery Halted";
                StatusMessage = $"SON backend exited repeatedly ({MaxAutoRestartAttempts} attempts). Review System Health before restarting.";
                _notificationCenter?.Push($"exit_limit_{DateTimeOffset.UtcNow.ToUnixTimeSeconds()}", "Recovery", "Error",
                    "Backend Recovery Limit Reached", StatusMessage, false, NavigationPage.SystemHealth);
                return;
            }

            int delayMs = _unexpectedExitCount switch
            {
                1 => 750,
                2 => 2000,
                _ => 4000
            };

            ConnectionStatus = $"Recovering ({_unexpectedExitCount}/{MaxAutoRestartAttempts})";
            StatusMessage = $"Backend exited unexpectedly ({exitCode}); attempting recovery in {delayMs}ms...";
            await Task.Delay(delayMs);
            bool recovered = await _backendProcessManager.EnsureBackendRunningAsync();
            IsConnected = recovered;
            ConnectionStatus = recovered ? "Online (Recovered)" : "Offline";
            StatusMessage = recovered
                ? "SON Rust backend automatically recovered."
                : (_backendProcessManager.LastError ?? "Automatic backend recovery failed.");
            _notificationCenter?.Push($"recovery_{DateTimeOffset.UtcNow.ToUnixTimeSeconds()}", "Recovery",
                recovered ? "Success" : "Error",
                recovered ? "Backend Automatically Recovered" : "Backend Recovery Failed",
                StatusMessage, false, NavigationPage.SystemHealth);
        }

        private void InitializeCommandPaletteItems()
        {
            AllCommands.Clear();

            // Primary
            AllCommands.Add(new CommandPaletteItem { Title = "Home", Subtitle = "Assistant status & overview", Category = "Primary", Shortcut = "Ctrl+1", IconKey = "GeometryHome", ExecuteAction = () => Navigate(NavigationPage.Home) });
            AllCommands.Add(new CommandPaletteItem { Title = "Chat", Subtitle = "Conversational workspace & tool results", Category = "Primary", Shortcut = "Ctrl+2", IconKey = "GeometryChat", ExecuteAction = () => Navigate(NavigationPage.Chat) });
            AllCommands.Add(new CommandPaletteItem { Title = "Voice", Subtitle = "Local STT, TTS & microphone controls", Category = "Primary", Shortcut = "Ctrl+3", IconKey = "GeometryVoice", ExecuteAction = () => Navigate(NavigationPage.Voice) });
            AllCommands.Add(new CommandPaletteItem { Title = "Memory", Subtitle = "Persistent facts & search", Category = "Primary", Shortcut = "Ctrl+4", IconKey = "GeometryMemory", ExecuteAction = () => Navigate(NavigationPage.Memory) });

            // Automation
            AllCommands.Add(new CommandPaletteItem { Title = "Workflows", Subtitle = "Durable multi-step execution & recovery", Category = "Automation", Shortcut = "Ctrl+5", IconKey = "GeometryWorkflows", ExecuteAction = () => Navigate(NavigationPage.Workflows) });
            AllCommands.Add(new CommandPaletteItem { Title = "Computer Use", Subtitle = "Windows UIA inspection & window capture", Category = "Automation", Shortcut = "Ctrl+6", IconKey = "GeometryComputerUse", ExecuteAction = () => Navigate(NavigationPage.ComputerUse) });
            AllCommands.Add(new CommandPaletteItem { Title = "Browser Sessions", Subtitle = "Isolated Chromium tabs & DOM inspection", Category = "Automation", Shortcut = "Ctrl+7", IconKey = "GeometryBrowser", ExecuteAction = () => Navigate(NavigationPage.BrowserSessions) });
            AllCommands.Add(new CommandPaletteItem { Title = "Automation Center", Subtitle = "Scheduled routines, triggers & safety pause", Category = "Automation", Shortcut = "Ctrl+8", IconKey = "GeometryAutomation", ExecuteAction = () => Navigate(NavigationPage.Automation) });

            // System
            AllCommands.Add(new CommandPaletteItem { Title = "Vision", Subtitle = "Screen understanding, OCR & camera lock", Category = "System", Shortcut = "Ctrl+9", IconKey = "GeometryVision", ExecuteAction = () => Navigate(NavigationPage.Vision) });
            AllCommands.Add(new CommandPaletteItem { Title = "System Health", Subtitle = "19-component telemetry & diagnostic bundle", Category = "System", Shortcut = "", IconKey = "GeometryCpu", ExecuteAction = () => Navigate(NavigationPage.SystemHealth) });
            AllCommands.Add(new CommandPaletteItem { Title = "Activity & Audit", Subtitle = "Notifications, pending approvals & audit log", Category = "System", Shortcut = "", IconKey = "GeometryActivity", ExecuteAction = () => Navigate(NavigationPage.ActivityAndAudit) });

            // Preferences
            AllCommands.Add(new CommandPaletteItem { Title = "Settings", Subtitle = "Themes, storage, accessibility & runtime", Category = "Preferences", Shortcut = "Ctrl+,", IconKey = "GeometrySettings", ExecuteAction = () => Navigate(NavigationPage.Settings) });
            AllCommands.Add(new CommandPaletteItem { Title = "Models", Subtitle = "Local Ollama models & VRAM residency", Category = "Preferences", Shortcut = "", IconKey = "GeometryModels", ExecuteAction = () => Navigate(NavigationPage.Models) });
            AllCommands.Add(new CommandPaletteItem { Title = "Security", Subtitle = "PolicyEngine, approvals & audit verification", Category = "Preferences", Shortcut = "Ctrl+0", IconKey = "GeometrySecurity", ExecuteAction = () => Navigate(NavigationPage.Security) });

            // Developer / Legacy Tools
            AllCommands.Add(new CommandPaletteItem { Title = "Files Inspector", Subtitle = "Browse & summarize local workspace files", Category = "Tools", Shortcut = "", IconKey = "GeometryFiles", ExecuteAction = () => Navigate(NavigationPage.Files) });
            AllCommands.Add(new CommandPaletteItem { Title = "Code Studio", Subtitle = "Code analysis & policy-checked command runner", Category = "Tools", Shortcut = "", IconKey = "GeometryCode", ExecuteAction = () => Navigate(NavigationPage.Code) });

            // Actions
            AllCommands.Add(new CommandPaletteItem { Title = "Toggle Right Context Panel", Subtitle = "Show or hide contextual details", Category = "Actions", Shortcut = "Ctrl+J", IconKey = "GeometryPanelRight", ExecuteAction = ToggleContextPanel });
            AllCommands.Add(new CommandPaletteItem { Title = "Toggle Notification Center", Subtitle = "Review alerts & pending approvals", Category = "Actions", Shortcut = "", IconKey = "GeometryBell", ExecuteAction = ToggleNotificationDrawer });
            AllCommands.Add(new CommandPaletteItem { Title = "Reconnect Rust Backend", Subtitle = "Re-establish Named Pipe IPC handshake", Category = "Actions", Shortcut = "F5", IconKey = "GeometryRefresh", ExecuteAction = () => _ = ReconnectBackendAsync() });
            AllCommands.Add(new CommandPaletteItem { Title = "Toggle Navigation Sidebar", Subtitle = "Expand or collapse left sidebar", Category = "Actions", Shortcut = "Ctrl+B", IconKey = "GeometrySidebar", ExecuteAction = ToggleSidebar });
            AllCommands.Add(new CommandPaletteItem { Title = "Toggle Dark / Light Theme", Subtitle = "Switch between Obsidian Dark & Porcelain Light", Category = "Actions", Shortcut = "", IconKey = "GeometrySettings", ExecuteAction = ToggleTheme });

            FilterCommands(string.Empty);
        }

        partial void OnCommandPaletteSearchChanged(string value)
        {
            FilterCommands(value);
        }

        private void FilterCommands(string query)
        {
            FilteredCommands.Clear();
            var matches = string.IsNullOrWhiteSpace(query)
                ? AllCommands
                : AllCommands.Where(c => c.Title.Contains(query, StringComparison.OrdinalIgnoreCase) ||
                                         c.Subtitle.Contains(query, StringComparison.OrdinalIgnoreCase) ||
                                         c.Category.Contains(query, StringComparison.OrdinalIgnoreCase));

            foreach (var item in matches)
            {
                FilteredCommands.Add(item);
            }
        }

        public async Task InitializeAsync()
        {
            _navigationService.NavigateTo(NavigationPage.Home);

            StatusMessage = "Establishing Named Pipe IPC connection with Rust backend...";
            bool ready = await _backendProcessManager.EnsureBackendRunningAsync();
            if (ready)
            {
                IsConnected = true;
                ConnectionStatus = "Online";
                StatusMessage = "Connected to SON Rust Orchestrator";
                if (!string.IsNullOrEmpty(_ipcClient.ActiveModel))
                {
                    ActiveModel = _ipcClient.ActiveModel;
                }
                await PollShellContextOnceAsync(CancellationToken.None);
            }
            else
            {
                IsConnected = false;
                ConnectionStatus = "Offline";
                SystemHealthLabel = "Unavailable";
                StatusMessage = _backendProcessManager.LastError ?? "Could not connect to backend.";
            }

            StartShellContextPolling();
        }

        private void StartShellContextPolling()
        {
            _shellMonitorCts?.Cancel();
            _shellMonitorCts?.Dispose();
            _shellMonitorCts = new CancellationTokenSource();
            var ct = _shellMonitorCts.Token;

            _ = Task.Run(async () =>
            {
                while (!ct.IsCancellationRequested)
                {
                    try
                    {
                        bool isMinimized = false;
                        if (Application.Current?.Dispatcher != null)
                        {
                            isMinimized = await Application.Current.Dispatcher.InvokeAsync(
                                () => Application.Current?.MainWindow?.WindowState == WindowState.Minimized);
                        }

                        await Task.Delay(isMinimized ? 12000 : 5000, ct);
                        if (!ct.IsCancellationRequested && _ipcClient.IsConnected)
                        {
                            await PollShellContextOnceAsync(ct);
                        }
                    }
                    catch (OperationCanceledException) { break; }
                    catch { }
                }
            }, ct);
        }

        public async Task PollShellContextOnceAsync(CancellationToken ct = default)
        {
            if (!_ipcClient.IsConnected) return;

            var healthTask = _ipcClient.GetSystemHealthAsync(ct);
            var approvalsTask = _ipcClient.GetPendingApprovalsAsync(ct);
            var autoTask = _ipcClient.GetAutomationCenterStatusAsync(ct);

            await Task.WhenAll(healthTask, approvalsTask, autoTask);

            var health = healthTask.Result;
            var approvals = approvalsTask.Result;
            var autoStatus = autoTask.Result;

            RunOnUi(() =>
            {
                if (health != null)
                {
                    SystemHealthLabel = health.OverallStatus;
                    RuntimeModeLabel = health.Limits.EffectiveMode;
                    var rs = health.ResourceSample;
                    ContextCpuText = $"{rs.CpuPercent:F1}%";
                    ContextRamText = rs.RamTotalBytes > 0
                        ? $"{rs.RamUsedBytes / (1024.0 * 1024.0 * 1024.0):F1} / {rs.RamTotalBytes / (1024.0 * 1024.0 * 1024.0):F1} GB"
                        : "Unavailable";
                    bool gpuOk = health.HealthSnapshot.Components.TryGetValue("gpu_telemetry", out var gp) && gp.Liveness;
                    ContextVramText = gpuOk && rs.VramTotalMb > 0
                        ? $"{rs.VramUsedMb} / {rs.VramTotalMb} MB"
                        : "Unavailable";

                    if (!string.Equals(health.Limits.PressureState, "normal", StringComparison.OrdinalIgnoreCase))
                    {
                        _notificationCenter?.Push(
                            $"pressure_{health.Limits.PressureState}",
                            "Pressure",
                            health.Limits.PressureState.Equals("critical", StringComparison.OrdinalIgnoreCase) ? "Error" : "Warning",
                            $"Resource Pressure: {health.Limits.PressureState}",
                            health.Limits.Reason,
                            false,
                            NavigationPage.SystemHealth);
                    }
                }

                if (approvals != null)
                {
                    foreach (var a in approvals)
                    {
                        _notificationCenter?.Push(
                            $"approval_{a.ApprovalId}",
                            "Approval",
                            "Warning",
                            $"Approval Required: {a.ToolName}",
                            $"Risk: {a.RiskLevel} · Args: {a.ArgumentsSummary}",
                            isApprovalRequired: true,
                            targetPage: NavigationPage.Security,
                            relatedId: a.ApprovalId);
                    }
                    _notificationCenter?.SyncPendingApprovalsCount(approvals.Count);
                    PendingApprovalBadgeCount = Math.Max(approvals.Count, _notificationCenter?.PendingApprovalCount ?? 0);
                }

                if (autoStatus != null)
                {
                    foreach (var n in autoStatus.Notifications)
                    {
                        string sev = n.Severity.ToLowerInvariant() switch
                        {
                            "error" or "critical" => "Error",
                            "warning" => "Warning",
                            "success" => "Success",
                            _ => "Info"
                        };
                        _notificationCenter?.Push(
                            $"routine_notif_{n.NotificationId}",
                            string.IsNullOrWhiteSpace(n.Category) ? "Routine" : n.Category,
                            sev,
                            n.Title,
                            n.Message,
                            isApprovalRequired: string.Equals(n.Category, "approval", StringComparison.OrdinalIgnoreCase),
                            targetPage: NavigationPage.Automation,
                            relatedId: n.RoutineId ?? n.RunId,
                            timestampText: n.CreatedAt);
                    }
                }
            });
        }

        [RelayCommand]
        public void Navigate(NavigationPage page)
        {
            _navigationService.NavigateTo(page);
            IsCommandPaletteOpen = false;
            IsNotificationDrawerOpen = false;
        }

        [RelayCommand]
        public void ToggleSidebar()
        {
            IsSidebarCollapsed = !IsSidebarCollapsed;
            _themeService?.SetSidebarCollapsed(IsSidebarCollapsed);
        }

        [RelayCommand]
        public void ToggleContextPanel()
        {
            IsContextPanelOpen = !IsContextPanelOpen;
        }

        [RelayCommand]
        public void ToggleNotificationDrawer()
        {
            IsNotificationDrawerOpen = !IsNotificationDrawerOpen;
            if (IsNotificationDrawerOpen)
            {
                IsPrivacyPopupOpen = false;
            }
        }

        [RelayCommand]
        public void ToggleCommandPalette()
        {
            IsCommandPaletteOpen = !IsCommandPaletteOpen;
            if (IsCommandPaletteOpen)
            {
                IsNotificationDrawerOpen = false;
                CommandPaletteSearch = string.Empty;
                FilterCommands(string.Empty);
            }
        }

        [RelayCommand]
        public void CloseCommandPalette()
        {
            IsCommandPaletteOpen = false;
        }

        [RelayCommand]
        public void ExecuteCommand(CommandPaletteItem? item)
        {
            if (item == null) return;
            IsCommandPaletteOpen = false;
            item.ExecuteAction?.Invoke();
        }

        [RelayCommand]
        public void TogglePrivacyPopup()
        {
            IsPrivacyPopupOpen = !IsPrivacyPopupOpen;
            if (IsPrivacyPopupOpen)
            {
                IsNotificationDrawerOpen = false;
            }
        }

        [RelayCommand]
        public void ToggleTheme()
        {
            if (_themeService == null) return;
            string next = _themeService.CurrentTheme.Contains("Light", StringComparison.OrdinalIgnoreCase)
                ? "Obsidian Dark"
                : "Porcelain Light";
            _themeService.SetTheme(next);
            StatusMessage = $"Switched interface theme to {next}.";
        }

        [RelayCommand]
        public void MarkNotificationRead(NotificationEntry? entry)
        {
            if (entry == null) return;
            _notificationCenter?.MarkAsRead(entry.Id);
        }

        [RelayCommand]
        public void ClearNotification(NotificationEntry? entry)
        {
            if (entry == null) return;
            if (_notificationCenter == null) return;
            bool removed = _notificationCenter.ClearNotification(entry.Id);
            if (!removed && entry.IsApprovalRequired)
            {
                StatusMessage = "Approval notifications cannot be dismissed blindly. Open Approvals to approve or reject explicitly.";
            }
        }

        [RelayCommand]
        public void MarkAllNotificationsRead()
        {
            _notificationCenter?.MarkAllAsRead();
        }

        [RelayCommand]
        public void ClearReadNotifications()
        {
            _notificationCenter?.ClearAllReadNonApproval();
        }

        [RelayCommand]
        public void OpenNotificationTarget(NotificationEntry? entry)
        {
            if (entry == null) return;
            _notificationCenter?.MarkAsRead(entry.Id);
            IsNotificationDrawerOpen = false;
            if (entry.TargetPage.HasValue)
            {
                Navigate(entry.TargetPage.Value);
            }
            else if (entry.IsApprovalRequired)
            {
                Navigate(NavigationPage.Security);
            }
        }

        [RelayCommand]
        private async Task ReconnectBackendAsync()
        {
            StatusMessage = "Reconnecting to Rust backend...";
            bool ready = await _backendProcessManager.EnsureBackendRunningAsync();
            StatusMessage = ready ? "Connected to SON Rust Orchestrator." : "Reconnection failed.";
            if (ready) await PollShellContextOnceAsync();
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
