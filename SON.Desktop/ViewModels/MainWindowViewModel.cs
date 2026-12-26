// SON.Desktop/ViewModels/MainWindowViewModel.cs — Unified V4.6 Three-Zone Shell ViewModel
//
// Architectural role in SON.Desktop:
//   - Root ViewModel bound to MainWindow; orchestrates the three-zone shell (left navigation rail, active workspace,
//     and collapsible right context panel), plus the Ctrl+K Command Palette, Notification Drawer, and Privacy popup.
//   - Owns backend startup (`InitializeAsync`), unexpected exit auto-recovery with bounded retries (`HandleUnexpectedBackendExitAsync`),
//     and periodic shell context polling (`StartShellContextPolling`) that keeps health/CPU/RAM/VRAM/approvals fresh.
//   - Thread safety: background pollers and IPC/process events marshal state changes to the UI thread via UiThread.Run.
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
    /// Shell-level ViewModel coordinating navigation, backend supervision, global polling,
    /// command palette filtering, and notification/confirmation overlays.
    /// </summary>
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
        private string windowTitle = "SON — Sentient Operating Nexus";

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
        private string activeUser = "Owner";

        [ObservableProperty]
        private string activeAssistantName = "Assistant";

        [ObservableProperty]
        private string activeOperatingModeBadge = "Local Only";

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
        private string statusMessage = "Your Personal AI. Your Digital Intelligence. Your Control.";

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
        private bool isHelpAboutOpen = false;

        [ObservableProperty]
        private string toastMessage = string.Empty;

        [ObservableProperty]
        private bool isToastVisible = false;

        [ObservableProperty]
        private string activeProfileId = "prof_default";

        [ObservableProperty]
        private string activeAvatarId = "monogram";

        [ObservableProperty]
        private ProfileSummaryDto? selectedProfile;

        public ObservableCollection<ProfileSummaryDto> AvailableProfiles { get; } = new();
        private bool _isSyncingProfiles;

        public bool ShowProviderPill => ActivePage is NavigationPage.Home or NavigationPage.Chat or NavigationPage.Providers or NavigationPage.Models;

        [ObservableProperty]
        private int unreadNotificationCount = 0;

        [ObservableProperty]
        private int pendingApprovalBadgeCount = 0;

        public event EventHandler<ProfileRecordDto>? ActiveProfileApplied;
        public ConfirmationService? Confirmation => _confirmationService;

        public ObservableCollection<CommandPaletteItem> AllCommands { get; } = new();
        public ObservableCollection<CommandPaletteItem> FilteredCommands { get; } = new();

        private const int MaxAutoRestartAttempts = 3;
        private int _unexpectedExitCount;
        private DateTime _lastUnexpectedExitUtc = DateTime.MinValue;

        /// <summary>
        /// Wires navigation, IPC connection state, backend exit recovery, notification badge sync,
        /// and the Ctrl+K command catalog.
        /// </summary>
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
                OnPropertyChanged(nameof(ShowProviderPill));
                if (page == NavigationPage.Home || page == NavigationPage.Chat)
                {
                    _ = RefreshProfileSelectorAsync();
                }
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
            _ipcClient.ActiveModelChanged += (_, model) =>
            {
                if (!string.IsNullOrWhiteSpace(model))
                {
                    RunOnUi(() => ActiveModel = model);
                }
            };

            _backendProcessManager.BackendExited += (_, exitCode) =>
            {
                _ = HandleUnexpectedBackendExitAsync(exitCode);
            };

            InitializeCommandPaletteItems();
        }

        /// <summary>
        /// Updates the shell header title and subtitle whenever the active <see cref="NavigationPage"/> changes.
        /// </summary>
        private void UpdatePageMetadata(NavigationPage page)
        {
            (ActivePageTitle, ActivePageSubtitle) = page switch
            {
                NavigationPage.Home => ("Home", "Assistant status, quick actions, active work, and live resource snapshot"),
                NavigationPage.MyWork => ("My Work & Approvals", "Pending human approvals, overdue goals, runtime posture, and artifact verification"),
                NavigationPage.GoalsProjects => ("Goals & Projects", "Active workspaces, milestones, completion progress, and Goal-to-Plan execution"),
                NavigationPage.Chat => ("Chat", "Local conversation workspace with tool transparency and code blocks"),
                NavigationPage.LiveComputer => ("Live Session", "Real-time multimodal screen perception, voice interaction, resource scheduler & emergency STOP"),
                NavigationPage.Voice => ("Voice", "Hands-free local WASAPI speech recognition and neural playback"),
                NavigationPage.Memory => ("Memory", "Persistent structured SQLite knowledge and recalled facts"),
                NavigationPage.Onboarding => ("Setup Wizard", "Personalize assistant identity, intelligence mode, and privacy"),
                NavigationPage.AssistantIdentity => ("Assistant & Profiles", "Independent assistant profiles, naming, and personality customization"),
                NavigationPage.Providers => ("AI Providers", "Local runtimes, cloud APIs, DPAPI BYOK keys, routing, and usage"),
                NavigationPage.Connectors => ("Connectors", "External service integrations with OAuth PKCE & DPAPI token vault"),
                NavigationPage.Skills => ("Skills", "Declarative SKILL.md modules and sandboxed extensions"),
                NavigationPage.PrivacyPermissions => ("Privacy & Permissions", "Local vs cloud consent boundaries, redaction, and exports"),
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
                _ => ("SON — Sentient Operating Nexus", "Your Personal AI. Your Digital Intelligence. Your Control.")
            };
        }

        /// <summary>
        /// Attempts bounded exponential-backoff recovery if <c>son-backend.exe</c> exits unexpectedly,
        /// halting automatically on configuration errors (exit code 2) or after <see cref="MaxAutoRestartAttempts"/>.
        /// </summary>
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
                RunOnUi(() =>
                {
                    ConnectionStatus = "Config Error";
                    StatusMessage = "SON backend exited with configuration error (code 2). Check settings or logs.";
                    _notificationCenter?.Push($"exit_cfg_{DateTimeOffset.UtcNow.ToUnixTimeSeconds()}", "Recovery", "Error",
                        "Backend Configuration Error", StatusMessage, false, NavigationPage.SystemHealth);
                });
                return;
            }

            if (_unexpectedExitCount > MaxAutoRestartAttempts)
            {
                RunOnUi(() =>
                {
                    ConnectionStatus = "Recovery Halted";
                    StatusMessage = $"SON backend exited repeatedly ({MaxAutoRestartAttempts} attempts). Review System Health before restarting.";
                    _notificationCenter?.Push($"exit_limit_{DateTimeOffset.UtcNow.ToUnixTimeSeconds()}", "Recovery", "Error",
                        "Backend Recovery Limit Reached", StatusMessage, false, NavigationPage.SystemHealth);
                });
                return;
            }

            int delayMs = _unexpectedExitCount switch
            {
                1 => 750,
                2 => 2000,
                _ => 4000
            };

            RunOnUi(() =>
            {
                ConnectionStatus = $"Recovering ({_unexpectedExitCount}/{MaxAutoRestartAttempts})";
                StatusMessage = $"Backend exited unexpectedly ({exitCode}); attempting recovery in {delayMs}ms...";
            });
            await Task.Delay(delayMs);
            bool recovered = await _backendProcessManager.EnsureBackendRunningAsync();
            RunOnUi(() =>
            {
                IsConnected = recovered;
                ConnectionStatus = recovered ? "Online (Recovered)" : "Offline";
                StatusMessage = recovered
                    ? "SON Rust backend automatically recovered."
                    : (_backendProcessManager.LastError ?? "Automatic backend recovery failed.");
                _notificationCenter?.Push($"recovery_{DateTimeOffset.UtcNow.ToUnixTimeSeconds()}", "Recovery",
                    recovered ? "Success" : "Error",
                    recovered ? "Backend Automatically Recovered" : "Backend Recovery Failed",
                    StatusMessage, false, NavigationPage.SystemHealth);
            });
        }

        /// <summary>
        /// Populates the Ctrl+K Command Palette with all workspace routes and global shell actions.
        /// </summary>
        private void InitializeCommandPaletteItems()
        {
            AllCommands.Clear();

            // Primary
            AllCommands.Add(new CommandPaletteItem { Title = "Home", Subtitle = "Assistant status & overview", Category = "Primary", Shortcut = "Ctrl+1", IconKey = "GeometryHome", ExecuteAction = () => Navigate(NavigationPage.Home) });
            AllCommands.Add(new CommandPaletteItem { Title = "My Work & Approvals", Subtitle = "Pending decisions, overdue items & artifact verifier", Category = "Primary", Shortcut = "", IconKey = "GeometryTasks", ExecuteAction = () => Navigate(NavigationPage.MyWork) });
            AllCommands.Add(new CommandPaletteItem { Title = "Goals & Projects", Subtitle = "Projects, goals, milestones & execution plans", Category = "Primary", Shortcut = "", IconKey = "GeometryWorkflows", ExecuteAction = () => Navigate(NavigationPage.GoalsProjects) });
            AllCommands.Add(new CommandPaletteItem { Title = "Chat", Subtitle = "Conversational workspace & tool results", Category = "Primary", Shortcut = "Ctrl+2", IconKey = "GeometryChat", ExecuteAction = () => Navigate(NavigationPage.Chat) });
            AllCommands.Add(new CommandPaletteItem { Title = "Live Session", Subtitle = "Real-time multimodal screen observation, voice interaction & STOP kill switch", Category = "Primary", Shortcut = "", IconKey = "GeometryComputerUse", ExecuteAction = () => Navigate(NavigationPage.LiveComputer) });
            AllCommands.Add(new CommandPaletteItem { Title = "Voice", Subtitle = "Local STT, TTS & microphone controls", Category = "Primary", Shortcut = "Ctrl+3", IconKey = "GeometryVoice", ExecuteAction = () => Navigate(NavigationPage.Voice) });
            AllCommands.Add(new CommandPaletteItem { Title = "Memory", Subtitle = "Persistent facts & search", Category = "Primary", Shortcut = "Ctrl+4", IconKey = "GeometryMemory", ExecuteAction = () => Navigate(NavigationPage.Memory) });
            AllCommands.Add(new CommandPaletteItem { Title = "Assistant & Profiles", Subtitle = "Switch profile, rename assistant & customize style", Category = "Personalization", Shortcut = "", IconKey = "GeometryHome", ExecuteAction = () => Navigate(NavigationPage.AssistantIdentity) });
            AllCommands.Add(new CommandPaletteItem { Title = "AI Providers", Subtitle = "Ollama, OpenAI, Anthropic, Gemini & DPAPI keys", Category = "Personalization", Shortcut = "", IconKey = "GeometryModels", ExecuteAction = () => Navigate(NavigationPage.Providers) });
            AllCommands.Add(new CommandPaletteItem { Title = "Connectors", Subtitle = "GitHub, Google Calendar & OAuth permissions", Category = "Personalization", Shortcut = "", IconKey = "GeometryBrowser", ExecuteAction = () => Navigate(NavigationPage.Connectors) });
            AllCommands.Add(new CommandPaletteItem { Title = "Skills", Subtitle = "Manage declarative & Python skills", Category = "Personalization", Shortcut = "", IconKey = "GeometryTasks", ExecuteAction = () => Navigate(NavigationPage.Skills) });
            AllCommands.Add(new CommandPaletteItem { Title = "Privacy & Permissions", Subtitle = "Local/Cloud mode, redaction & profile export", Category = "Personalization", Shortcut = "", IconKey = "GeometrySecurity", ExecuteAction = () => Navigate(NavigationPage.PrivacyPermissions) });
            AllCommands.Add(new CommandPaletteItem { Title = "Setup Wizard", Subtitle = "Run personal assistant onboarding wizard", Category = "Personalization", Shortcut = "", IconKey = "GeometrySettings", ExecuteAction = () => Navigate(NavigationPage.Onboarding) });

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

        /// <summary>
        /// Navigates to Home, ensures the Rust backend is running and authenticated, performs an initial
        /// shell context poll, and starts the adaptive background shell monitor loop.
        /// </summary>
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
                var activeProf = await _ipcClient.GetActiveProfileAsync();
                if (activeProf != null)
                {
                    RunOnUi(() =>
                    {
                        ApplyActiveProfileToShell(activeProf);
                        if (!activeProf.Onboarding.Completed && !activeProf.Onboarding.Skipped)
                        {
                            _navigationService.NavigateTo(NavigationPage.Onboarding);
                        }
                    });
                }
                await RefreshProfileSelectorAsync();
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

        /// <summary>
        /// Polls system health, pending approvals, and routine notifications every 5s (or 12s while minimized).
        /// </summary>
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

        /// <summary>
        /// Executes a parallel IPC fan-out (<c>system.health</c>, <c>approvals_list</c>, <c>automation.get_status</c>)
        /// and reconciles the shell badges and notification drawer on the UI thread.
        /// </summary>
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
                    _notificationCenter?.ReconcileActiveApprovals(approvals.Select(a => a.ApprovalId).ToList());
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

        /// <summary>Navigates to <paramref name="page"/> and dismisses open transient overlays.</summary>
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
            ShowToast($"Theme: {next}");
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

        /// <summary>Manually restarts or re-authenticates the backend IPC session (bound to F5).</summary>
        [RelayCommand]
        private async Task ReconnectBackendAsync()
        {
            StatusMessage = "Reconnecting to Rust backend...";
            bool ready = await _backendProcessManager.EnsureBackendRunningAsync();
            StatusMessage = ready ? "Connected to SON Rust Orchestrator." : "Reconnection failed.";
            if (ready) await PollShellContextOnceAsync();
        }

        /// <summary>Updates shell identity chrome from an updated profile record cleanly on the UI thread.</summary>
        public void ApplyProfileRecord(ProfileRecordDto rec) => RunOnUi(() => ApplyActiveProfileToShell(rec));

        private void ApplyActiveProfileToShell(ProfileRecordDto activeProf)
        {
            ActiveProfileId = activeProf.ProfileId;
            ActiveAssistantName = string.IsNullOrWhiteSpace(activeProf.Identity.Name) ? "Assistant" : activeProf.Identity.Name;
            ActiveUser = string.IsNullOrWhiteSpace(activeProf.OwnerDisplayName) ? "Owner" : activeProf.OwnerDisplayName;
            ActiveAvatarId = activeProf.Identity.Avatar ?? "monogram";
            ActiveOperatingModeBadge = activeProf.OperatingMode switch
            {
                "cloud_powered" => "Cloud Powered",
                "hybrid" => "Hybrid",
                _ => "Local Only"
            };
            WindowTitle = $"SON · {ActiveAssistantName}";
            ActiveProfileApplied?.Invoke(this, activeProf);
        }

        public async Task RefreshProfileSelectorAsync()
        {
            if (!_ipcClient.IsConnected) return;
            try
            {
                var listResult = await _ipcClient.ListProfilesAsync();
                var profiles = listResult?.Profiles ?? new System.Collections.Generic.List<ProfileSummaryDto>();
                var active = listResult?.ActiveProfile ?? await _ipcClient.GetActiveProfileAsync();
                RunOnUi(() =>
                {
                    _isSyncingProfiles = true;
                    try
                    {
                        if (active != null) ApplyActiveProfileToShell(active);
                        AvailableProfiles.Clear();
                        foreach (var p in profiles) AvailableProfiles.Add(p);
                        SelectedProfile = AvailableProfiles.FirstOrDefault(p => p.IsActive)
                                          ?? AvailableProfiles.FirstOrDefault(p => p.ProfileId == ActiveProfileId)
                                          ?? AvailableProfiles.FirstOrDefault();
                    }
                    finally
                    {
                        _isSyncingProfiles = false;
                    }
                });
            }
            catch { }
        }

        partial void OnSelectedProfileChanged(ProfileSummaryDto? value)
        {
            if (_isSyncingProfiles || value == null || string.Equals(value.ProfileId, ActiveProfileId, StringComparison.OrdinalIgnoreCase))
                return;
            _ = SwitchActiveProfileAsync(value.ProfileId);
        }

        [RelayCommand]
        public async Task SwitchActiveProfileAsync(string? profileId)
        {
            if (string.IsNullOrWhiteSpace(profileId)) return;
            var switched = await _ipcClient.SwitchProfileAsync(profileId);
            if (switched != null)
            {
                RunOnUi(() =>
                {
                    ApplyActiveProfileToShell(switched);
                    try
                    {
                        var chat = App.Services?.GetService(typeof(ChatViewModel)) as ChatViewModel;
                        chat?.SwitchProfileScope(switched.ProfileId, switched.Identity.Name);
                    }
                    catch { }
                    ShowToast($"Switched active assistant to {switched.Identity.Name}");
                });
                await RefreshProfileSelectorAsync();
            }
        }

        [RelayCommand]
        public void StartNewConversation()
        {
            Navigate(NavigationPage.Chat);
            try
            {
                if (CurrentView is ChatViewModel chatVm)
                {
                    chatVm.NewConversationCommand.Execute(null);
                }
            }
            catch { }
        }

        [RelayCommand]
        public void ToggleHelpAbout()
        {
            IsHelpAboutOpen = !IsHelpAboutOpen;
            if (IsHelpAboutOpen)
            {
                IsNotificationDrawerOpen = false;
                IsPrivacyPopupOpen = false;
                IsCommandPaletteOpen = false;
            }
        }

        private CancellationTokenSource? _toastCts;

        public void ShowToast(string message)
        {
            if (string.IsNullOrWhiteSpace(message)) return;
            ToastMessage = message;
            IsToastVisible = true;
            _toastCts?.Cancel();
            _toastCts?.Dispose();
            var cts = new CancellationTokenSource();
            _toastCts = cts;
            _ = Task.Run(async () =>
            {
                try
                {
                    await Task.Delay(3200, cts.Token);
                    RunOnUi(() => IsToastVisible = false);
                }
                catch { }
            });
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
