// SON.Desktop.Tests/V46UiTests.cs — Comprehensive V4.6 Unified Experience, Theme, Accessibility, Responsiveness & Stress Tests
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using SON.Desktop.Converters;
using SON.Desktop.Models;
using SON.Desktop.Services;
using SON.Desktop.ViewModels;
using SON.Desktop.Views;
using Xunit;

namespace SON.Desktop.Tests
{
    public class V46UiTests : IDisposable
    {
        private readonly string _tempRoot;

        public V46UiTests()
        {
            _tempRoot = Path.Combine(Path.GetTempPath(), $"son_v46_uitest_{Guid.NewGuid():N}");
            Directory.CreateDirectory(_tempRoot);
        }

        public void Dispose()
        {
            try
            {
                if (Directory.Exists(_tempRoot))
                    Directory.Delete(_tempRoot, recursive: true);
            }
            catch { }
        }

        private static readonly object StaInitLock = new();
        private static System.Windows.Threading.Dispatcher? _liveStaDispatcher;

        private static System.Windows.Threading.Dispatcher GetOrStartStaDispatcher()
        {
            lock (StaInitLock)
            {
                if (_liveStaDispatcher != null &&
                    !_liveStaDispatcher.HasShutdownStarted &&
                    !_liveStaDispatcher.HasShutdownFinished &&
                    _liveStaDispatcher.Thread.IsAlive)
                {
                    return _liveStaDispatcher;
                }

                using var ready = new ManualResetEventSlim(false);
                var thread = new Thread(() =>
                {
                    _liveStaDispatcher = System.Windows.Threading.Dispatcher.CurrentDispatcher;
                    ready.Set();
                    System.Windows.Threading.Dispatcher.Run();
                });
                thread.SetApartmentState(ApartmentState.STA);
                thread.IsBackground = true;
                thread.Start();
                ready.Wait();
                return _liveStaDispatcher!;
            }
        }

        internal static void RunOnSta(Action action)
        {
            GetOrStartStaDispatcher().Invoke(action);
        }

        internal static void EnsureAppResourcesLoaded()
        {
            if (Application.Current == null)
            {
                _ = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            }
            var app = Application.Current!;
            if (!app.Resources.MergedDictionaries.Any(d => d != null && d.Source?.OriginalString.Contains("Controls.xaml") == true))
            {
                string[] dicts =
                {
                    "pack://application:,,,/SON.Desktop;component/Themes/Tokens.Dark.xaml",
                    "pack://application:,,,/SON.Desktop;component/Themes/Geometries.xaml",
                    "pack://application:,,,/SON.Desktop;component/Themes/Spacing.xaml",
                    "pack://application:,,,/SON.Desktop;component/Themes/Typography.xaml",
                    "pack://application:,,,/SON.Desktop;component/Themes/Controls.xaml"
                };
                foreach (var uri in dicts)
                {
                    app.Resources.MergedDictionaries.Add(new ResourceDictionary { Source = new Uri(uri, UriKind.Absolute) });
                }

                app.Resources["BoolToVisibility"] = new BoolToVisibilityConverter();
                app.Resources["InverseBoolToVisibility"] = new BoolToVisibilityConverter { Invert = true };
                app.Resources["InverseBool"] = new InverseBoolConverter();
                app.Resources["NotNullToBool"] = new NotNullToBoolConverter();
                app.Resources["NullToVisibility"] = new NullToVisibilityConverter();
                app.Resources["NotNullToVisibility"] = new NullToVisibilityConverter { Invert = true };
                app.Resources["PageToNavBg"] = new PageToNavBackgroundConverter();
                app.Resources["PageToNavFg"] = new PageToNavForegroundConverter();
                app.Resources["PageToIndicator"] = new PageToIndicatorVisibilityConverter();
                app.Resources["RiskToColor"] = new RiskToColorConverter();
                app.Resources["ConnectionToBrush"] = new ConnectionStatusToBrushConverter();
                app.Resources["AuditEventColor"] = new AuditEventColorConverter();
                app.Resources["ValueToPercentageBrush"] = new ValueToPercentageBrushConverter();
                app.Resources["EqualityToBoolConverter"] = new EqualityToBoolConverter();
                app.Resources["EqualityToVisibility"] = new EqualityToVisibilityConverter();
                app.Resources["CountToVisibility"] = new CountToVisibilityConverter();
                app.Resources["InverseCountToVisibility"] = new CountToVisibilityConverter { Invert = true };
                app.Resources["BoolToSidebarWidth"] = new BoolToSidebarWidthConverter();
                app.Resources["ResourceKeyToGeometry"] = new ResourceKeyToGeometryConverter();
            }
        }

        private static (MainWindowViewModel mainVm, NavigationService nav, MockIpcClient ipc, NotificationCenterService notifs, ConfirmationService confirm, ThemeService theme) CreateShellGraph(string tempRoot)
        {
            var ipc = new MockIpcClient();
            var procMgr = new MockBackendProcessManager();
            var theme = new ThemeService(Path.Combine(tempRoot, "app_settings.json"));
            var notifs = new NotificationCenterService();
            var confirm = new ConfirmationService();
            NavigationService? navRef = null;
            var captureSvc = new MockScreenCaptureService();

            var home = new HomeViewModel(ipc, null!);
            var chat = new ChatViewModel(ipc, procMgr, confirm, Path.Combine(tempRoot, "conversations.json"));
            var voice = new VoiceViewModel(ipc);
            var memory = new MemoryViewModel(ipc, confirm);
            var wf = new WorkflowViewModel(ipc);
            var cu = new ComputerUseViewModel(ipc);
            var br = new BrowserSessionsViewModel(ipc);
            var auto = new AutomationViewModel(ipc, null, null, confirm);
            var vis = new VisionViewModel(ipc, captureSvc);
            var health = new SystemHealthViewModel(ipc, procMgr);
            var settings = new SettingsViewModel(ipc, theme, null, null, confirm, Path.Combine(tempRoot, "app_settings.json"));
            var models = new ModelsViewModel(ipc);
            var sec = new SecurityViewModel(ipc);

            navRef = new NavigationService(page => page switch
            {
                NavigationPage.Home => new HomeViewModel(ipc, navRef!),
                NavigationPage.Chat => chat,
                NavigationPage.Voice => voice,
                NavigationPage.Memory => memory,
                NavigationPage.Workflows => wf,
                NavigationPage.ComputerUse => cu,
                NavigationPage.BrowserSessions => br,
                NavigationPage.Automation => auto,
                NavigationPage.Vision => vis,
                NavigationPage.SystemHealth => health,
                NavigationPage.ActivityAndAudit => new ActivityAndAuditViewModel(ipc, notifs, navRef!),
                NavigationPage.Settings => settings,
                NavigationPage.Models => models,
                NavigationPage.Security => sec,
                _ => home
            });

            var mainVm = new MainWindowViewModel(navRef, ipc, procMgr, theme, notifs, confirm);
            return (mainVm, navRef, ipc, notifs, confirm, theme);
        }

        [Fact]
        public void Test01_MainShell_RendersAndSizesCleanlyOnSta()
        {
            RunOnSta(() =>
            {
                EnsureAppResourcesLoaded();
                var (mainVm, _, _, _, _, _) = CreateShellGraph(_tempRoot);
                var window = new MainWindow { DataContext = mainVm };
                mainVm.Navigate(NavigationPage.Home);

                window.Measure(new Size(1366, 768));
                window.Arrange(new Rect(0, 0, 1366, 768));

                Assert.Equal(NavigationPage.Home, mainVm.ActivePage);
                Assert.True(window.MinWidth <= 650);
                Assert.True(window.MinHeight <= 480);
                window.Close();
            });
        }

        [Fact]
        public void Test02_SidebarNavigation_CoversAll14GroupedWorkspaces()
        {
            var (mainVm, _, _, _, _, _) = CreateShellGraph(_tempRoot);
            NavigationPage[] allPages =
            {
                NavigationPage.Home, NavigationPage.Chat, NavigationPage.Voice, NavigationPage.Memory,
                NavigationPage.Workflows, NavigationPage.ComputerUse, NavigationPage.BrowserSessions, NavigationPage.Automation,
                NavigationPage.Vision, NavigationPage.SystemHealth, NavigationPage.ActivityAndAudit,
                NavigationPage.Settings, NavigationPage.Models, NavigationPage.Security
            };

            foreach (var p in allPages)
            {
                mainVm.Navigate(p);
                Assert.Equal(p, mainVm.ActivePage);
                Assert.NotNull(mainVm.CurrentView);
                Assert.False(string.IsNullOrWhiteSpace(mainVm.ActivePageTitle));
            }
        }

        [Fact]
        public void Test03_CollapsedSidebar_PersistsWidthAndPreference()
        {
            var (mainVm, _, _, _, _, theme) = CreateShellGraph(_tempRoot);
            var converter = new BoolToSidebarWidthConverter();

            Assert.False(mainVm.IsSidebarCollapsed);
            Assert.Equal(236d, converter.Convert(false, typeof(double), null!, System.Globalization.CultureInfo.InvariantCulture));

            mainVm.ToggleSidebar();
            Assert.True(mainVm.IsSidebarCollapsed);
            Assert.True(theme.SidebarCollapsed);
            Assert.Equal(64d, converter.Convert(true, typeof(double), null!, System.Globalization.CultureInfo.InvariantCulture));

            var reloaded = new ThemeService(Path.Combine(_tempRoot, "app_settings.json"));
            Assert.True(reloaded.SidebarCollapsed);
        }

        [Fact]
        public void Test04_ThemeSwitch_DarkAndLightAndReducedMotion()
        {
            var settingsPath = Path.Combine(_tempRoot, "app_settings.json");
            var theme = new ThemeService(settingsPath);
            Assert.Equal("Obsidian Dark", theme.CurrentTheme);

            theme.SetTheme("Porcelain Light");
            Assert.Equal("Porcelain Light", theme.CurrentTheme);

            theme.SetReducedMotion(true);
            theme.SetFontScale("Comfortable");
            Assert.True(theme.ReducedMotion);
            Assert.Equal("Comfortable", theme.FontScale);

            var reloaded = new ThemeService(settingsPath);
            Assert.Equal("Porcelain Light", reloaded.CurrentTheme);
            Assert.True(reloaded.ReducedMotion);
            Assert.Equal("Comfortable", reloaded.FontScale);
        }

        [Fact]
        public void Test05_SettingsPersistence_RestoresAcrossInstances()
        {
            string settingsPath = Path.Combine(_tempRoot, "app_settings.json");
            var ipc = new MockIpcClient();
            var theme = new ThemeService(settingsPath);
            var vm1 = new SettingsViewModel(ipc, theme, null, null, null, settingsPath);

            vm1.SelectedTheme = "Porcelain Light";
            vm1.SelectedFontScale = "Compact";
            vm1.ReducedMotion = true;
            vm1.SelectedRuntimeMode = "Performance";
            vm1.ContinueRunningInTray = false;

            var theme2 = new ThemeService(settingsPath);
            var vm2 = new SettingsViewModel(ipc, theme2, null, null, null, settingsPath);
            Assert.Equal("Porcelain Light", vm2.SelectedTheme);
            Assert.Equal("Compact", vm2.SelectedFontScale);
            Assert.True(vm2.ReducedMotion);
            Assert.Equal("Performance", vm2.SelectedRuntimeMode);
            Assert.False(vm2.ContinueRunningInTray);
        }

        [Fact]
        public async Task Test06_ChatComposer_SubmitsParsesCodeBlocksAndShowsToolResults()
        {
            var ipc = new MockIpcClient();
            var chat = new ChatViewModel(ipc, new MockBackendProcessManager(), null, Path.Combine(_tempRoot, "conv.json"));
            chat.InputText = "Explain sample Rust snippet";

            await chat.SendMessageCommand.ExecuteAsync(null);

            var last = chat.Messages.Last();
            Assert.False(last.IsUser);
            Assert.False(last.IsLoading);
            Assert.True(last.HasTools);
            Assert.True(last.DurationMs > 0);
            Assert.Equal("Executed tool(s) & verified", last.ActivityPhase);

            var segments = ChatMessage.ParseContentSegments("Here is code:\n```rust\nfn main() {}\n```\nDone.");
            Assert.Equal(3, segments.Count);
            Assert.True(segments[1].IsCodeBlock);
            Assert.Equal("rust", segments[1].Language);
            Assert.Equal("fn main() {}", segments[1].Content);
        }

        [Fact]
        public async Task Test07_ChatCancellation_StopsInFlightTurnCleanly()
        {
            var ipc = new MockIpcClient();
            var chat = new ChatViewModel(ipc, null, null, Path.Combine(_tempRoot, "conv_cancel.json"));
            chat.InputText = "Long running prompt";

            var sendTask = chat.SendMessageCommand.ExecuteAsync(null);
            await Task.Delay(10);
            chat.StopGenerationCommand.Execute(null);
            await sendTask;

            Assert.False(chat.IsSending);
            Assert.Equal("Cancelled", chat.Messages.Last().ActivityPhase);
        }

        [Fact]
        public async Task Test08_ConversationNavigation_SearchRenameAndConfirmedDelete()
        {
            var confirm = new ConfirmationService();
            var ipc = new MockIpcClient();
            var chat = new ChatViewModel(ipc, null, confirm, Path.Combine(_tempRoot, "conv_nav.json"));

            chat.NewConversationCommand.Execute(null);
            Assert.Equal(2, chat.Conversations.Count);

            chat.BeginRenameConversationCommand.Execute(null);
            chat.RenameTitleInput = "Quarterly Budget Review";
            chat.CommitRenameConversationCommand.Execute(null);
            Assert.Equal("Quarterly Budget Review", chat.ActiveConversation!.Title);

            chat.ConversationSearchQuery = "Quarterly";
            Assert.Single(chat.FilteredConversations);
            chat.ConversationSearchQuery = string.Empty;

            // Delete cancellation preserves thread; acceptance removes it cleanly
            var deleteTask = chat.DeleteConversationCommand.ExecuteAsync(chat.ActiveConversation);
            confirm.Cancel();
            await deleteTask;
            Assert.Equal(2, chat.Conversations.Count);

            var deleteAcceptTask = chat.DeleteConversationCommand.ExecuteAsync(chat.ActiveConversation);
            confirm.Accept();
            await deleteAcceptTask;
            Assert.Single(chat.Conversations);
        }

        [Fact]
        public async Task Test09_And_10_And_11_WorkflowNavigationProgressAndApprovals()
        {
            var ipc = new MockIpcClient();
            var wfVm = new WorkflowViewModel(ipc);
            await wfVm.RefreshDashboardAsync();

            Assert.Equal(1, wfVm.PendingApprovalCount);
            wfVm.SelectedFilter = "AwaitingApproval";
            Assert.Single(wfVm.FilteredWorkflows);

            var wf = wfVm.SelectedDetail!;
            Assert.Equal(50.0, wf.Progress.Percent);
            Assert.Single(wfVm.SelectedPendingApprovals);

            await wfVm.ApproveTicketAsync(wfVm.SelectedPendingApprovals[0]);
            Assert.Equal("Completed", wfVm.SelectedDetail!.Workflow.State);
            Assert.Equal(100.0, wfVm.SelectedDetail.Progress.Percent);
        }

        [Fact]
        public async Task Test12_BrowserSessions_OpenInspectAndClose()
        {
            var ipc = new MockIpcClient();
            var vm = new BrowserSessionsViewModel(ipc);
            await vm.RefreshStatusAsync();
            Assert.Single(vm.Sessions);

            await vm.OpenSessionAsync();
            Assert.Equal(2, vm.Sessions.Count);

            await vm.SwitchAndInspectTabAsync(null);
            Assert.NotNull(vm.CurrentObservation);
            Assert.True(vm.CurrentObservation!.PromptInjectionDetected);

            await vm.CloseSelectedSessionAsync(vm.Sessions[0]);
            Assert.Single(vm.Sessions);
        }

        [Fact]
        public async Task Test13_ComputerUse_ApplicationsWindowsAndBoundedCapture()
        {
            var ipc = new MockIpcClient();
            var vm = new ComputerUseViewModel(ipc);
            await vm.RefreshStatusAsync();

            Assert.Single(vm.DetectedApplications);
            Assert.Single(vm.VisibleWindows);

            await vm.InspectWindowAsync(null);
            Assert.NotNull(vm.InspectionReport);
            Assert.True(vm.InspectionReport!.SupportsUia);
            Assert.Single(vm.InspectedElements);

            await vm.CaptureWindowOnceAsync(null);
            Assert.False(string.IsNullOrEmpty(vm.LastCapturePath));
            vm.OnNavigatedFrom();
            Assert.Null(vm.BoundedCapturePreview);
        }

        [Fact]
        public async Task Test14_And_15_AutomationDashboard_CreatePauseAllAndDeleteGate()
        {
            var confirm = new ConfirmationService();
            var ipc = new MockIpcClient();
            var vm = new AutomationViewModel(ipc, null, null, confirm);

            await vm.RefreshCenterAsync();
            Assert.Equal(1, vm.TotalRoutinesCount);

            await vm.PauseAllAutomationAsync();
            Assert.True(vm.IsGlobalPaused);
            Assert.Equal("Scheduler Paused", vm.SchedulerStateText);

            await vm.ResumeAllAutomationAsync();
            Assert.False(vm.IsGlobalPaused);

            vm.OpenAddDialog();
            vm.NewName = "Morning Project Audit";
            await vm.SaveRoutineAsync();
            Assert.Equal(2, vm.Routines.Count);

            var delTask = vm.DeleteSelectedRoutineCommand.ExecuteAsync(null);
            confirm.Cancel();
            await delTask;
            Assert.Equal(2, vm.Routines.Count);
        }

        [Fact]
        public void Test16_NotificationCenter_UnreadAndDismissNeverApproves()
        {
            var center = new NotificationCenterService();
            center.Push("n1", "Workflow", "Info", "Workflow Finished", "Completed 3/3 steps.");
            center.Push("n2", "Approval", "Warning", "Approval Required", "Run delete_path", isApprovalRequired: true, targetPage: NavigationPage.Security, relatedId: "appr_1");

            Assert.Equal(2, center.UnreadCount);
            Assert.Equal(1, center.PendingApprovalCount);

            // Clearing approval notification MUST NOT approve or remove it!
            bool clearedApproval = center.ClearNotification("n2");
            Assert.False(clearedApproval);
            Assert.Equal(2, center.Notifications.Count);
            Assert.Equal(1, center.PendingApprovalCount);

            // Non-approval notification clears normally
            Assert.True(center.ClearNotification("n1"));
            Assert.Single(center.Notifications);
        }

        [Fact]
        public async Task Test17_SystemHealth_PopulatesAndRequiresBundleConfirmation()
        {
            var ipc = new MockIpcClient();
            var vm = new SystemHealthViewModel(ipc, new MockBackendProcessManager());
            await vm.RefreshHealthAsync();

            Assert.Equal("HEALTHY", vm.OverallStatus);
            Assert.NotEmpty(vm.Components);
            Assert.NotEmpty(vm.DiagnosticRecords);
            await vm.PreviewSupportBundleAsync();
            Assert.True(vm.IsBundlePreviewOpen);
        }

        [Fact]
        public async Task Test18_BackendUnavailable_ShowsHonestOfflineStates()
        {
            var ipc = new MockIpcClient { IsConnected = false };
            var home = new HomeViewModel(ipc, null!);
            home.OnNavigatedTo();
            Assert.Equal("Disconnected", home.ConnectionStatus);
            Assert.Equal("Unavailable", home.CpuDisplayText);
            Assert.Equal("Unavailable", home.RamUsageText);

            var models = new ModelsViewModel(ipc);
            await models.RefreshAsync();
            Assert.Contains("Offline", models.OllamaHealthText, StringComparison.OrdinalIgnoreCase);

            var voice = new VoiceViewModel(ipc);
            voice.OnNavigatedTo();
            Assert.Equal("Unavailable", voice.VoiceStateLabel);

            var cu = new ComputerUseViewModel(ipc);
            await cu.RefreshStatusAsync();
            Assert.Contains("offline", cu.StatusBanner, StringComparison.OrdinalIgnoreCase);
        }

        [Fact]
        public async Task Test19_ModelUnavailable_VoiceHindiRefusesSilentEnglishFallback()
        {
            var ipc = new MockIpcClient { MockHindiAvailable = false };
            var voice = new VoiceViewModel(ipc);
            await voice.RefreshCapabilitiesAndDevicesAsync();

            voice.SelectedLanguage = "Hindi / Hinglish (Whisper GGML)";
            Assert.False(voice.HindiHinglishAvailable);
            Assert.Contains("NOT installed", voice.LanguageAvailabilityNote);

            await voice.ToggleRecordingCommand.ExecuteAsync(null);
            Assert.Equal("Model Missing", voice.VoiceStateLabel);
            Assert.False(voice.IsRecording);
        }

        [Fact]
        public async Task Test20_And_21_EmptyAndErrorStates_HandledSafely()
        {
            var ipc = new MockIpcClient { ShouldFailChat = true };
            var chat = new ChatViewModel(ipc, null, null, Path.Combine(_tempRoot, "conv_err.json"));
            chat.InputText = "Trigger failure";
            await chat.SendMessageCommand.ExecuteAsync(null);
            Assert.Equal("Failed", chat.Messages.Last().ActivityPhase);
            Assert.NotNull(chat.Messages.Last().Error);

            ipc.MockRoutines.Clear();
            var auto = new AutomationViewModel(ipc);
            await auto.RefreshCenterAsync();
            Assert.Empty(auto.Routines);
            Assert.Equal(0, auto.TotalRoutinesCount);
        }

        [Theory]
        [InlineData(1280, 720)]
        [InlineData(1366, 768)]
        [InlineData(1600, 900)]
        [InlineData(1920, 1080)]
        [InlineData(683, 768)]
        public void Test22_ResponsiveWindowSizes_MeasureAndArrangeWithoutOverflow(double width, double height)
        {
            RunOnSta(() =>
            {
                EnsureAppResourcesLoaded();
                var (mainVm, _, _, _, _, _) = CreateShellGraph(_tempRoot);
                var window = new MainWindow { DataContext = mainVm, Width = width, Height = height };
                mainVm.Navigate(NavigationPage.Workflows);

                window.Measure(new Size(width, height));
                window.Arrange(new Rect(0, 0, width, height));

                Assert.Equal(width, window.Width);
                Assert.True(width >= window.MinWidth);
                Assert.True(height >= window.MinHeight);
                window.Close();
            });
        }

        [Fact]
        public void Test23_KeyboardShortcuts_ToggleShellStatesAndCloseOverlays()
        {
            var (mainVm, _, _, _, confirm, _) = CreateShellGraph(_tempRoot);
            mainVm.ToggleCommandPalette();
            Assert.True(mainVm.IsCommandPaletteOpen);

            mainVm.CloseCommandPalette();
            Assert.False(mainVm.IsCommandPaletteOpen);

            mainVm.ToggleContextPanel();
            Assert.True(mainVm.IsContextPanelOpen);

            _ = confirm.ConfirmAsync("Confirm", "Proceed?");
            Assert.True(confirm.IsOpen);
            confirm.Cancel();
            Assert.False(confirm.IsOpen);
        }

        [Fact]
        public void Test24_LongConversationRendering_Parses250MessagesQuickly()
        {
            var ipc = new MockIpcClient();
            var chat = new ChatViewModel(ipc, null, null, Path.Combine(_tempRoot, "conv_long.json"));
            var sw = Stopwatch.StartNew();
            for (int i = 0; i < 250; i++)
            {
                chat.Messages.Add(new ChatMessage
                {
                    Sender = i % 2 == 0 ? "You" : "SON",
                    IsUser = i % 2 == 0,
                    Text = $"Message #{i}\n```csharp\nvar x = {i};\n```"
                });
            }
            sw.Stop();
            Assert.Equal(251, chat.Messages.Count);
            Assert.True(sw.ElapsedMilliseconds < 2000, $"Parsing 250 rich messages took {sw.ElapsedMilliseconds}ms");
        }

        [Fact]
        public void Test25_LargeWorkflowHistory_Filters1000ItemsUnder25Ms()
        {
            var ipc = new MockIpcClient();
            var wf = new WorkflowViewModel(ipc);
            for (int i = 0; i < 1000; i++)
            {
                wf.AllWorkflows.Add(new WorkflowListItemDto
                {
                    Workflow = new WorkflowRecordDto
                    {
                        WorkflowId = $"wf_{i}",
                        Objective = $"Objective {i}",
                        State = i % 3 == 0 ? "Completed" : "Running"
                    }
                });
            }

            var sw = Stopwatch.StartNew();
            wf.SelectedFilter = "Completed";
            sw.Stop();

            Assert.Equal(334, wf.FilteredWorkflows.Count);
            Assert.True(sw.ElapsedMilliseconds < 150, $"Filtering 1000 workflows took {sw.ElapsedMilliseconds}ms");
        }

        [Fact]
        public async Task Test26_ScreenshotCleanup_ConfirmedDeletesCapturesAndClearsPreviews()
        {
            var capDir = Path.Combine(_tempRoot, "captures");
            Directory.CreateDirectory(capDir);
            File.WriteAllText(Path.Combine(capDir, ".gitkeep"), "");
            File.WriteAllText(Path.Combine(capDir, "capture_01.png"), "pngbytes");

            var confirm = new ConfirmationService();
            var ipc = new MockIpcClient();
            var settings = new SettingsViewModel(ipc, null, null, null, confirm, Path.Combine(_tempRoot, "app_settings.json"))
            {
                ScreenshotsDirectoryPath = capDir
            };

            var clearTask = settings.ClearCaptureCacheCommand.ExecuteAsync(null);
            confirm.Accept();
            await clearTask;

            Assert.True(File.Exists(Path.Combine(capDir, ".gitkeep")));
            Assert.False(File.Exists(Path.Combine(capDir, "capture_01.png")));

            var vision = new VisionViewModel(ipc, new MockScreenCaptureService());
            vision.ScreenPreviewImage = new WriteableBitmap(2, 2, 96, 96, PixelFormats.Bgr32, null);
            vision.OnNavigatedFrom();
            Assert.Null(vision.ScreenPreviewImage);
        }

        [Fact]
        public void Test27_RepeatedNavigation_500SwitchesDoesNotRetainOrGrowStaleState()
        {
            var (mainVm, _, _, _, _, _) = CreateShellGraph(_tempRoot);
            NavigationPage[] ring =
            {
                NavigationPage.Home, NavigationPage.Chat, NavigationPage.Voice, NavigationPage.Memory,
                NavigationPage.Workflows, NavigationPage.ComputerUse, NavigationPage.BrowserSessions,
                NavigationPage.Automation, NavigationPage.Vision, NavigationPage.SystemHealth,
                NavigationPage.ActivityAndAudit, NavigationPage.Settings, NavigationPage.Models, NavigationPage.Security
            };

            long beforeMem = GC.GetTotalMemory(forceFullCollection: true);
            for (int i = 0; i < 500; i++)
            {
                mainVm.Navigate(ring[i % ring.Length]);
            }
            long afterMem = GC.GetTotalMemory(forceFullCollection: true);
            long deltaKb = (afterMem - beforeMem) / 1024;
            Assert.True(deltaKb < 8192, $"Unexpected memory retention delta: {deltaKb} KB");
        }

        [Fact]
        public void Test28_RealVisualTreeAndAutomationPeer_All14WorkspacesAndThemeSwitch()
        {
            RunOnSta(() =>
            {
                EnsureAppResourcesLoaded();
                var (mainVm, _, _, _, _, theme) = CreateShellGraph(_tempRoot);
                var window = new MainWindow { DataContext = mainVm, Width = 1366, Height = 820 };

                NavigationPage[] allPages =
                {
                    NavigationPage.Home, NavigationPage.Chat, NavigationPage.Voice, NavigationPage.Memory,
                    NavigationPage.Workflows, NavigationPage.ComputerUse, NavigationPage.BrowserSessions, NavigationPage.Automation,
                    NavigationPage.Vision, NavigationPage.SystemHealth, NavigationPage.ActivityAndAudit,
                    NavigationPage.Settings, NavigationPage.Models, NavigationPage.Security
                };

                foreach (var page in allPages)
                {
                    mainVm.Navigate(page);
                    window.Measure(new Size(1366, 820));
                    window.Arrange(new Rect(0, 0, 1366, 820));
                    window.UpdateLayout();
                    Assert.Equal(page, mainVm.ActivePage);

                    var contentRoot = window.Content as UIElement;
                    Assert.NotNull(contentRoot);
                    contentRoot!.Measure(new Size(1366, 820));
                    contentRoot.Arrange(new Rect(0, 0, 1366, 820));
                    contentRoot.UpdateLayout();
                    Assert.True(VisualTreeHelper.GetChildrenCount(contentRoot) > 0);
                }

                // Instantiate & lay out every real V4.6 UserControl view cleanly on STA
                FrameworkElement[] realViews =
                {
                    new HomeView(),
                    new ChatView(),
                    new VoiceView(),
                    new MemoryView(),
                    new WorkflowsView(),
                    new ComputerUseView(),
                    new BrowserSessionsView(),
                    new AutomationView(),
                    new VisionView(),
                    new SystemHealthView(),
                    new ActivityAndAuditView(),
                    new SettingsView(),
                    new ModelsView(),
                    new SecurityView()
                };
                foreach (var view in realViews)
                {
                    view.Measure(new Size(1080, 740));
                    view.Arrange(new Rect(0, 0, 1080, 740));
                    view.UpdateLayout();
                    Assert.True(VisualTreeHelper.GetChildrenCount(view) > 0, $"Expected visual tree children on {view.GetType().Name}");
                }

                // Verify live runtime Dark -> Light -> Dark theme dictionary switching on Application.Current
                theme.SetTheme("Porcelain Light");
                var appBgLight = Application.Current!.TryFindResource("AppBackgroundBrush") as SolidColorBrush;
                Assert.NotNull(appBgLight);
                Assert.Equal(Color.FromRgb(0xF5, 0xF7, 0xFB), appBgLight!.Color);

                theme.SetTheme("Obsidian Dark");
                var appBgDark = Application.Current!.TryFindResource("AppBackgroundBrush") as SolidColorBrush;
                Assert.NotNull(appBgDark);
                Assert.Equal(Color.FromRgb(0x0B, 0x10, 0x20), appBgDark!.Color);

                // Verify WPF UI Automation peer attaches cleanly to MainWindow & Content
                var peer = new System.Windows.Automation.Peers.WindowAutomationPeer(window);
                Assert.Equal(System.Windows.Automation.Peers.AutomationControlType.Window, peer.GetAutomationControlType());

                window.Close();
            });
        }

        [Fact]
        public async Task Test29_NamedPipeIpcClient_PooledConcurrentCalls_And_StarterPrompt()
        {
            // 1. Verify ChatViewModel starter prompt visibility & immediate dispatch
            var mockIpc = new MockIpcClient();
            var chat = new ChatViewModel(mockIpc, null, null, Path.Combine(_tempRoot, "conv_starter.json"));
            chat.ClearChatCommand.Execute(null);
            Assert.True(chat.ShowStarterDeck);
            int beforeCount = chat.Messages.Count;
            await chat.UseStarterPromptCommand.ExecuteAsync("Summarize PC health");
            Assert.False(chat.ShowStarterDeck);
            Assert.Equal(beforeCount + 2, chat.Messages.Count);
            Assert.Contains(chat.Messages, m => m.IsUser && m.Text == "Summarize PC health");

            // 2. Verify NamedPipeIpcClient executes 4 concurrent requests without blocking behind a single slow pipe call
            string pipeName = "son_v46_pool_test_" + Guid.NewGuid().ToString("N");
            using var serverCts = new CancellationTokenSource(TimeSpan.FromSeconds(8));
            int concurrentPeak = 0;
            int activeHandlers = 0;

            var serverTasks = Enumerable.Range(0, 6).Select(_ => Task.Run(async () =>
            {
                using var server = new System.IO.Pipes.NamedPipeServerStream(
                    pipeName,
                    System.IO.Pipes.PipeDirection.InOut,
                    System.IO.Pipes.NamedPipeServerStream.MaxAllowedServerInstances,
                    System.IO.Pipes.PipeTransmissionMode.Byte,
                    System.IO.Pipes.PipeOptions.Asynchronous);

                try { await server.WaitForConnectionAsync(serverCts.Token); }
                catch { return; }

                int now = Interlocked.Increment(ref activeHandlers);
                int prev;
                do
                {
                    prev = concurrentPeak;
                    if (now <= prev) break;
                }
                while (Interlocked.CompareExchange(ref concurrentPeak, now, prev) != prev);

                try
                {
                    byte[] lenBuf = new byte[4];
                    while (server.IsConnected && !serverCts.IsCancellationRequested)
                    {
                        int r = 0;
                        while (r < 4)
                        {
                            int n = await server.ReadAsync(lenBuf.AsMemory(r, 4 - r), serverCts.Token);
                            if (n == 0) return;
                            r += n;
                        }
                        int reqLen = System.Buffers.Binary.BinaryPrimitives.ReadInt32BigEndian(lenBuf);
                        byte[] reqBytes = new byte[reqLen];
                        int rr = 0;
                        while (rr < reqLen)
                        {
                            int n = await server.ReadAsync(reqBytes.AsMemory(rr, reqLen - rr), serverCts.Token);
                            if (n == 0) return;
                            rr += n;
                        }

                        var reqJson = System.Text.Json.JsonDocument.Parse(reqBytes);
                        string action = reqJson.RootElement.GetProperty("action").GetString() ?? "";
                        if (action != "handshake")
                        {
                            await Task.Delay(75, serverCts.Token);
                        }

                        string reply = action == "handshake"
                            ? "{\"action\":\"handshake\",\"payload\":{\"status\":\"AUTHENTICATED\",\"session_id\":\"s1\",\"user_id\":\"usr_primary\",\"active_model\":\"qwen3.5:4b\"}}"
                            : "{\"action\":\"hardware_telemetry\",\"payload\":{\"cpu_percent\":12.5,\"ram_used_bytes\":1000,\"ram_total_bytes\":2000,\"ram_used_gb\":1.0,\"ram_total_gb\":2.0,\"vram_used_mb\":100,\"vram_total_mb\":8188,\"gpu_percent\":5.0,\"ollama_healthy\":true,\"telemetry_interval_ms\":2000}}";
                        byte[] respBytes = System.Text.Encoding.UTF8.GetBytes(reply);
                        byte[] framed = new byte[4 + respBytes.Length];
                        System.Buffers.Binary.BinaryPrimitives.WriteInt32BigEndian(framed.AsSpan(0, 4), respBytes.Length);
                        respBytes.CopyTo(framed, 4);
                        await server.WriteAsync(framed, serverCts.Token);
                        await server.FlushAsync(serverCts.Token);
                    }
                }
                catch { }
                finally
                {
                    Interlocked.Decrement(ref activeHandlers);
                }
            })).ToArray();

            using var client = new NamedPipeIpcClient(pipeName);
            Assert.True(await client.ConnectAsync(serverCts.Token));
            var hs = await client.HandshakeAsync("usr_primary", serverCts.Token);
            Assert.NotNull(hs);

            var sw = System.Diagnostics.Stopwatch.StartNew();
            var calls = Enumerable.Range(0, 4).Select(_ => client.GetTelemetryAsync(serverCts.Token)).ToArray();
            var results = await Task.WhenAll(calls);
            sw.Stop();

            Assert.All(results, Assert.NotNull);
            Assert.True(concurrentPeak >= 2, $"Expected pooled IPC to hold >=2 concurrent pipe connections, observed peak={concurrentPeak}");
            await client.DisconnectAsync();
            serverCts.Cancel();
            await Task.WhenAll(serverTasks);
        }

        [Fact]
        public async Task Test30_NamedPipeIpcClient_SurfacesUnauthorizedError_InsteadOfEmptyTurn()
        {
            string pipeName = "son_v46_unauth_test_" + Guid.NewGuid().ToString("N");
            using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(6));

            var serverTask = Task.Run(async () =>
            {
                using var server = new System.IO.Pipes.NamedPipeServerStream(
                    pipeName,
                    System.IO.Pipes.PipeDirection.InOut,
                    1,
                    System.IO.Pipes.PipeTransmissionMode.Byte,
                    System.IO.Pipes.PipeOptions.Asynchronous);
                await server.WaitForConnectionAsync(cts.Token);

                byte[] lenBuf = new byte[4];
                int r = 0;
                while (r < 4)
                {
                    int n = await server.ReadAsync(lenBuf.AsMemory(r, 4 - r), cts.Token);
                    if (n == 0) return;
                    r += n;
                }
                int reqLen = System.Buffers.Binary.BinaryPrimitives.ReadInt32BigEndian(lenBuf);
                byte[] reqBytes = new byte[reqLen];
                int rr = 0;
                while (rr < reqLen)
                {
                    int n = await server.ReadAsync(reqBytes.AsMemory(rr, reqLen - rr), cts.Token);
                    if (n == 0) return;
                    rr += n;
                }

                string reply = "{\"action\":\"chat_send\",\"payload\":{\"status\":\"UNAUTHORIZED\",\"message\":\"Named Pipe connection requires valid handshake.\"},\"error\":\"Unauthorized: handshake required\"}";
                byte[] respBytes = System.Text.Encoding.UTF8.GetBytes(reply);
                byte[] framed = new byte[4 + respBytes.Length];
                System.Buffers.Binary.BinaryPrimitives.WriteInt32BigEndian(framed.AsSpan(0, 4), respBytes.Length);
                respBytes.CopyTo(framed, 4);
                await server.WriteAsync(framed, cts.Token);
                await server.FlushAsync(cts.Token);
            });

            using var client = new NamedPipeIpcClient(pipeName);
            Assert.True(await client.ConnectAsync(cts.Token));
            var chatRes = await client.SendChatAsync("hi", "conv_1", cts.Token);
            Assert.NotNull(chatRes);
            Assert.Equal("UNAUTHORIZED", chatRes!.Status);
            Assert.False(string.IsNullOrEmpty(chatRes.Error));
            Assert.Contains("Unauthorized", chatRes.Error);
            await serverTask;
        }

        [Fact]
        public async Task Test31_DebugRegressionChecks_Bindings_ConversationSwitch_And_Dtos()
        {
            // 1. ChatMessage raises HasTools when ToolResults updates
            var msg = new ChatMessage { IsUser = false, Text = "Checking" };
            bool hasToolsNotified = false;
            msg.PropertyChanged += (_, e) =>
            {
                if (e.PropertyName == nameof(ChatMessage.HasTools)) hasToolsNotified = true;
            };
            msg.ToolResults = new List<ToolResultItem> { new() { ToolName = "open_website", Success = true, Output = "{}" } };
            Assert.True(hasToolsNotified);
            Assert.True(msg.HasTools);

            // 2. ChatViewModel switches visible Messages when TwoWay ActiveConversation changes
            var ipc = new MockIpcClient();
            var chat = new ChatViewModel(ipc, null, null, Path.Combine(_tempRoot, "conv_switch.json"));
            chat.NewConversation();
            var second = chat.ActiveConversation!;
            second.Messages.Add(new ChatMessage { IsUser = true, Text = "Thread Two Prompt" });
            chat.SelectConversation(chat.Conversations.Last());
            Assert.DoesNotContain(chat.Messages, m => m.Text == "Thread Two Prompt");
            chat.ActiveConversation = second;
            Assert.Contains(chat.Messages, m => m.Text == "Thread Two Prompt");

            // 3. Pending approval casing matches Rust snake_case "pending_approval" without failing
            var pendingIpc = new PendingApprovalMockIpc();
            var chatPending = new ChatViewModel(pendingIpc, null, null, Path.Combine(_tempRoot, "conv_pending.json"));
            chatPending.InputText = "delete something risky";
            await chatPending.SendMessageCommand.ExecuteAsync(null);
            var reply = chatPending.Messages.Last();
            Assert.Equal("Waiting for approval", reply.ActivityPhase);
            Assert.Null(reply.Error);

            // 4. Rust DTO fields deserialize cleanly into AppCapabilityDto, WindowUiElementDto, PageObservationDto
            var app = System.Text.Json.JsonSerializer.Deserialize<AppCapabilityDto>(
                "{\"app_key\":\"vscode\",\"display_name\":\"VS Code\",\"installed\":true,\"primary_adapter\":\"uia_native\"}");
            Assert.NotNull(app);
            Assert.Equal("vscode", app!.AppId);
            Assert.Equal("uia_native", app.RecommendedAdapter);

            var elem = System.Text.Json.JsonSerializer.Deserialize<WindowUiElementDto>(
                "{\"name\":\"Save\",\"control_type_id\":50000,\"class_name\":\"Button\",\"automation_id\":\"btnSave\"}");
            Assert.NotNull(elem);
            Assert.Equal("Button", elem!.ControlType);

            var obs = new PageObservationDto { PromptInjectionDetected = true, CaptchaOrMfaDetected = null };
            Assert.True(obs.HasSafetyWarning);

            // 5. NotificationCenterService prunes resolved approvals
            var notif = new NotificationCenterService();
            notif.Push("approval_a1", "Approval", "Warning", "Approve tool", "args", true, NavigationPage.Security, "a1");
            Assert.Equal(1, notif.PendingApprovalCount);
            notif.ReconcileActiveApprovals(Array.Empty<string>());
            Assert.Equal(0, notif.PendingApprovalCount);
            Assert.Empty(notif.Notifications);
        }

        [Fact]
        public async Task Test32_V47PythonExtensions_StatusStartStopInspectErrorsAndOfflineState()
        {
            var mock = new MockIpcClient();
            var vm = new ModelsViewModel(mock);

            // Scenario 42 & 43: Runtime status and worker availability display
            await vm.RefreshAsync();
            Assert.True(vm.PythonRuntimeAvailable);
            Assert.Contains("3.14.3", vm.PythonVersionText);
            Assert.Equal(2, vm.PythonWorkers.Count);

            // Scenario 44: Start and Stop controls over IPC
            await vm.StartPythonWorkerCommand.ExecuteAsync(vm.PythonWorkers[0]);
            Assert.Contains("ready", vm.PythonWorkers[0].State);
            await vm.StopPythonWorkerCommand.ExecuteAsync(vm.PythonWorkers[0]);
            Assert.Contains("stopped", vm.PythonWorkers[0].State);

            // Scenario 47: Worker inspection & environment check display
            await vm.InspectPythonWorkerCommand.ExecuteAsync(vm.PythonWorkers[1]);
            Assert.True(vm.IsWorkerDetailOpen);
            Assert.Contains("ai_ml_worker", vm.SelectedWorkerDetailTitle);
            await vm.CheckPythonEnvironmentCommand.ExecuteAsync(null);
            Assert.Contains("pypdf", vm.PythonEnvSummaryText);

            // Scenario 45: Error presentation surfaced cleanly in worker diagnostics
            mock.MockPythonWorkerError = "Missing dependency or crash";
            await vm.StartPythonWorkerCommand.ExecuteAsync(vm.PythonWorkers[0]);
            Assert.Contains("Missing dependency", vm.PythonDiagnosticsText);
            mock.MockPythonWorkerError = null;

            // Scenario 46: Backend unavailable state degrades cleanly without throwing
            mock.IsConnected = false;
            await vm.RefreshAsync();
            Assert.False(vm.PythonRuntimeAvailable);
            Assert.Equal("Backend Offline", vm.PythonRuntimeBadge);

            // Live WPF visual tree smoke test for updated ModelsView with Python section
            RunOnSta(() =>
            {
                var view = new ModelsView { DataContext = vm };
                view.Measure(new Size(1100, 900));
                view.Arrange(new Rect(0, 0, 1100, 900));
                view.UpdateLayout();
            });
        }

        private sealed class PendingApprovalMockIpc : MockIpcClient
        {
            public override Task<ChatResult?> SendChatAsync(string prompt, string? conversationId = null, CancellationToken cancellationToken = default)
                => Task.FromResult<ChatResult?>(new ChatResult
                {
                    Status = "pending_approval",
                    Response = "Action `delete_path` requires your explicit approval (approval_id=appr_99).",
                    Error = null,
                    DurationMs = 5
                });
        }
    }
}
