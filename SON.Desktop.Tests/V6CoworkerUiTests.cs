// SON.Desktop.Tests/V6CoworkerUiTests.cs — V6.0 Coworker Workspaces, Goals, Side Chats, 3-Tier Connectors & Memory Tests
using System;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using SON.Desktop.Models;
using SON.Desktop.Services;
using SON.Desktop.ViewModels;
using SON.Desktop.Views;
using Xunit;

namespace SON.Desktop.Tests
{
    public class V6CoworkerUiTests
    {
        [Fact]
        public async Task Test55_GoalsProjectsViewModel_TracksProgressAndPlanBlueprints()
        {
            var mock = new MockIpcClient();
            var vm = new GoalsProjectsViewModel(mock);

            vm.NewProjectName = "SON V6 Launch";
            vm.NewProjectWorkspace = @"C:\AI\SON";
            vm.NewProjectDescription = "Ship coworker experience";
            await vm.CreateProjectCommand.ExecuteAsync(null);
            Assert.Single(vm.Projects);

            vm.NewGoalTitle = "Finish Desktop UX";
            vm.NewGoalDescription = "Add My Work and Goals workspaces";
            await vm.CreateGoalCommand.ExecuteAsync(null);
            Assert.Single(vm.Goals);

            vm.NewMilestoneTitle = "Build Views";
            await vm.AddMilestoneCommand.ExecuteAsync(null);
            vm.NewMilestoneTitle = "Run Tests";
            await vm.AddMilestoneCommand.ExecuteAsync(null);
            await vm.RefreshAllCommand.ExecuteAsync(null);
            Assert.Equal(2, vm.SelectedGoal!.Milestones.Count);

            await vm.CompleteMilestoneCommand.ExecuteAsync(vm.SelectedGoal.Milestones[0]);
            Assert.Equal(50.0, vm.SelectedGoal!.ProgressPercent);

            await vm.GeneratePlanBlueprintCommand.ExecuteAsync(null);
            Assert.Contains("Run Tests", vm.GeneratedPlanPreview);
        }

        [Fact]
        public async Task Test56_MyWorkViewModel_DisplaysMonitoringApprovalsAndVerifiesArtifacts()
        {
            var mock = new MockIpcClient();
            await mock.CreateGoalAsync("Overdue Demo", "Check summary");
            var vm = new MyWorkViewModel(mock);

            await vm.RefreshSummaryCommand.ExecuteAsync(null);
            Assert.Equal(1, vm.PendingApprovalsCount);
            Assert.Equal(1, vm.OverdueGoalsCount);

            vm.ArtifactPathInput = @"C:\AI\SON\dist\report.docx";
            await vm.VerifyArtifactCommand.ExecuteAsync(null);
            Assert.NotNull(vm.LastArtifactReport);
            Assert.True(vm.LastArtifactReport!.StructurallyValid);

            await vm.ApproveItemCommand.ExecuteAsync(vm.PendingApprovals[0]);
            Assert.Equal(1, mock.ResolveApprovalCalls);
        }

        [Fact]
        public async Task Test57_ConnectorsViewModel_SavesThreeTierScopedPermissions()
        {
            var mock = new MockIpcClient();
            mock.MockConnectors.Add(new ConnectorSummaryDto
            {
                ConnectorId = "gmail",
                Kind = "gmail",
                DisplayName = "Gmail",
                Connected = true,
                ReadOnly = true,
                PermissionTier = "read_only"
            });

            var vm = new ConnectorsViewModel(mock);
            await vm.RefreshConnectorsAsync();
            vm.SelectedConnector = vm.Connectors.First(c => c.ConnectorId == "gmail");
            vm.ReadOnlyMode = false;
            vm.SelectedPermissionTier = "allow_specific_actions";
            vm.AllowedOperationsCsv = "send_message";

            await vm.SaveConnectorPermissionsCommand.ExecuteAsync(null);
            var updated = mock.MockConnectors.First(c => c.ConnectorId == "gmail");
            Assert.Equal("allow_specific_actions", updated.PermissionTier);
            Assert.Contains("send_message", updated.AllowedOperations);
        }

        [Fact]
        public async Task Test58_MemoryViewModel_SupportsPinAndExcludeControls()
        {
            var mock = new MockIpcClient();
            var vm = new MemoryViewModel(mock);
            await vm.LoadFactsAsync();
            vm.SelectedFact = vm.Facts[0];

            await vm.PinSelectedFactCommand.ExecuteAsync(null);
            Assert.Contains("Pinned memory", vm.StatusMessage);

            await vm.ExcludeSelectedFactCommand.ExecuteAsync(null);
            Assert.Contains("Excluded memory", vm.StatusMessage);
        }

        [Fact]
        public void Test59_CoworkerViews_RenderCleanlyInObsidianAndPorcelainThemes()
        {
            V46UiTests.RunOnSta(() =>
            {
                V46UiTests.EnsureAppResourcesLoaded();
                var theme = new ThemeService(Path.Combine(Path.GetTempPath(), $"son_v6_theme_{Guid.NewGuid():N}.json"));
                foreach (var themeName in new[] { "Obsidian Dark", "Porcelain Light" })
                {
                    theme.SetTheme(themeName);
                    var myWork = new MyWorkView { DataContext = new MyWorkViewModel(new MockIpcClient()) };
                    var goals = new GoalsProjectsView { DataContext = new GoalsProjectsViewModel(new MockIpcClient()) };
                    myWork.Measure(new System.Windows.Size(1100, 800));
                    myWork.Arrange(new System.Windows.Rect(0, 0, 1100, 800));
                    goals.Measure(new System.Windows.Size(1100, 800));
                    goals.Arrange(new System.Windows.Rect(0, 0, 1100, 800));
                    Assert.True(myWork.ActualWidth > 0);
                    Assert.True(goals.ActualWidth > 0);
                }
            });
        }

        [Fact]
        public async Task Test60_Regression_IsolatedRootNoLegacyLeak_DynamicHardwareSpecs_And_ThemeSync()
        {
            // BUG-QA-001: Isolated SON_ROOT_DIR must NOT auto-seed developer C:\AI\SON databases
            string? prevRoot = Environment.GetEnvironmentVariable("SON_ROOT_DIR");
            string? prevSeed = Environment.GetEnvironmentVariable("SON_SEED_LEGACY");
            string isolated = Path.Combine(Path.GetTempPath(), $"son_isolated_qa_{Guid.NewGuid():N}");
            try
            {
                Environment.SetEnvironmentVariable("SON_ROOT_DIR", isolated);
                Environment.SetEnvironmentVariable("SON_SEED_LEGACY", null);
                SonPaths.SeedLegacyUserDataIfNeeded();
                Assert.False(File.Exists(Path.Combine(isolated, "memory", "son_structured.db")));
                Assert.False(File.Exists(Path.Combine(isolated, "config", "routines.json")));
            }
            finally
            {
                Environment.SetEnvironmentVariable("SON_ROOT_DIR", prevRoot);
                Environment.SetEnvironmentVariable("SON_SEED_LEGACY", prevSeed);
                try { Directory.Delete(isolated, true); } catch { }
            }

            // BUG-QA-002 & BUG-QA-004: V6.0 version badge, live hardware telemetry, ThemeService sync, and Chat identity sync
            var mock = new MockIpcClient();
            await mock.ConnectAsync();
            var theme = new ThemeService(Path.Combine(Path.GetTempPath(), $"son_v6_settings_{Guid.NewGuid():N}.json"));
            var settings = new SettingsViewModel(
                mock,
                theme,
                settingsPath: Path.Combine(Path.GetTempPath(), $"son_v6_app_{Guid.NewGuid():N}.json"));

            Assert.Contains("V6.0", settings.AppVersion);
            Assert.DoesNotContain("Ryzen 7 7840HS", settings.HardwareSpecs);
            settings.OnNavigatedTo();
            await Task.Delay(150);
            Assert.Contains("RAM", settings.HardwareSpecs);

            theme.SetTheme(ThemeService.LightThemeName);
            await Task.Delay(50);
            Assert.Equal(ThemeService.LightThemeName, settings.SelectedTheme);

            var chat = new ChatViewModel(mock, null, null, Path.Combine(Path.GetTempPath(), $"son_v6_chat_{Guid.NewGuid():N}.json"));
            chat.SyncAssistantIdentity("Nova", "orb", "hybrid");
            Assert.Equal("Nova", chat.ActiveAssistantName);
            Assert.Equal("Hybrid", chat.ActiveOperatingModeLabel);
        }

        [Fact]
        public void Test61_MainWindow_ResponsiveAcrossAllTargetResolutionsAndDpi()
        {
            V46UiTests.RunOnSta(() =>
            {
                V46UiTests.EnsureAppResourcesLoaded();
                var mockIpc = new MockIpcClient();
                var theme = new ThemeService(Path.Combine(Path.GetTempPath(), $"son_v6_resp_{Guid.NewGuid():N}.json"));
                var pages = new Func<object>[]
                {
                    () => new HomeView { DataContext = new HomeViewModel(mockIpc, new NavigationService(_ => new SystemHealthViewModel(mockIpc, new MockBackendProcessManager()))) },
                    () => new ChatView { DataContext = new ChatViewModel(mockIpc) },
                    () => new SystemHealthView { DataContext = new SystemHealthViewModel(mockIpc, new MockBackendProcessManager()) },
                    () => new SettingsView { DataContext = new SettingsViewModel(mockIpc, theme) },
                    () => new GoalsProjectsView { DataContext = new GoalsProjectsViewModel(mockIpc) },
                    () => new MyWorkView { DataContext = new MyWorkViewModel(mockIpc) },
                };
                var sizes = new (double w, double h)[]
                {
                    (960, 700),
                    (1280, 720),
                    (1366, 768),
                    (1600, 900),
                    (1920, 1080),
                    (2560, 1440),
                };

                foreach (var themeName in new[] { ThemeService.DarkThemeName, ThemeService.LightThemeName })
                {
                    theme.SetTheme(themeName);
                    foreach (var makeView in pages)
                    {
                        var view = (System.Windows.FrameworkElement)makeView();
                        foreach (var (w, h) in sizes)
                        {
                            view.Measure(new System.Windows.Size(w, h));
                            view.Arrange(new System.Windows.Rect(0, 0, w, h));
                            view.UpdateLayout();
                            Assert.True(view.DesiredSize.Width <= w + 1.0,
                                $"{view.GetType().Name} overflowed width at {w}x{h} ({themeName}): {view.DesiredSize.Width}");
                            Assert.True(view.ActualWidth > 0 && view.ActualHeight > 0);
                        }
                    }
                }
            });
        }

        [Fact]
        public void Test62_ConnectorsViewModel_ValidatesOAuthAuthorizeUriSchemes()
        {
            Assert.True(ConnectorsViewModel.IsSafeAuthorizeUri("https://github.com/login/oauth/authorize?client_id=123"));
            Assert.True(ConnectorsViewModel.IsSafeAuthorizeUri("http://127.0.0.1:49210/oauth"));
            Assert.False(ConnectorsViewModel.IsSafeAuthorizeUri("http://evil.example.com/oauth"));
            Assert.False(ConnectorsViewModel.IsSafeAuthorizeUri(@"file:///C:/Windows/System32/cmd.exe"));
            Assert.False(ConnectorsViewModel.IsSafeAuthorizeUri("ms-msdt:/id%20PCWDiagnostic"));
            Assert.False(ConnectorsViewModel.IsSafeAuthorizeUri("javascript:alert(1)"));
            Assert.False(ConnectorsViewModel.IsSafeAuthorizeUri(""));
        }

        [Fact]
        public void Test63_AppleLiquidGlassTokensAndThemeSwap()
        {
            V46UiTests.RunOnSta(() =>
            {
                V46UiTests.EnsureAppResourcesLoaded();
                var app = System.Windows.Application.Current!;
                var theme = new ThemeService(Path.Combine(Path.GetTempPath(), $"son_v61_glass_{Guid.NewGuid():N}.json"));

                string[] glassKeys =
                {
                    "WindowShellBackdropBrush",
                    "SidebarGlassBrush",
                    "TopbarGlassBrush",
                    "GlassCardSurfaceBrush",
                    "GlassElevatedBrush",
                    "GlassModalSurfaceBrush",
                    "MiniGlassBackdropBrush",
                    "MiniGlassWellBrush",
                    "GlassSpecularBorderBrush",
                    "GlassElevatedBorderBrush",
                    "GlassTopSheenBrush",
                    "AccentPillGradientBrush",
                    "GlassHeroAuraBrush",
                };

                foreach (string mode in new[] { ThemeService.DarkThemeName, ThemeService.LightThemeName })
                {
                    theme.SetTheme(mode);
                    theme.SetAccent("Violet");

                    foreach (string key in glassKeys)
                    {
                        Assert.NotNull(app.Resources[key]);
                    }

                    var miniGlass = Assert.IsType<System.Windows.Media.LinearGradientBrush>(app.Resources["MiniGlassBackdropBrush"]);
                    Assert.All(miniGlass.GradientStops, stop => Assert.True(stop.Color.A < 255, $"Expected translucent alpha for {mode} MiniGlassBackdropBrush"));

                    var shellGlass = Assert.IsType<System.Windows.Media.LinearGradientBrush>(app.Resources["WindowShellBackdropBrush"]);
                    Assert.All(shellGlass.GradientStops, stop => Assert.True(stop.Color.A < 255, $"Expected translucent alpha for {mode} WindowShellBackdropBrush"));

                    var accentPill = Assert.IsType<System.Windows.Media.LinearGradientBrush>(app.Resources["AccentPillGradientBrush"]);
                    Assert.True(accentPill.GradientStops.Count >= 2);
                }
            });
        }

        [Fact]
        public async Task Test64_MiniCompanion_TransparentAppleGlassAndCompactHudMode()
        {
            var mockIpc = new MockIpcClient();
            await mockIpc.ConnectAsync();
            var mockCapture = new MockScreenCaptureService();
            var vm = new MiniCompanionViewModel(mockIpc, mockCapture);

            Assert.False(vm.IsCompactGlassMode);
            vm.ToggleCompactGlassModeCommand.Execute(null);
            Assert.True(vm.IsCompactGlassMode);

            // Submitting a response automatically expands from compact pill so the reply is readable
            vm.PromptText = "Summarize CPU headroom";
            await vm.SubmitPromptCommand.ExecuteAsync(null);
            Assert.True(vm.HasResponse);
            Assert.False(vm.IsCompactGlassMode);

            V46UiTests.RunOnSta(() =>
            {
                V46UiTests.EnsureAppResourcesLoaded();
                var theme = new ThemeService(Path.Combine(Path.GetTempPath(), $"son_v61_mini_{Guid.NewGuid():N}.json"));
                var win = new MiniCompanionWindow(vm, theme);
                Assert.False(win.AllowsTransparency);
                Assert.Equal(System.Windows.Media.Colors.Transparent, ((System.Windows.Media.SolidColorBrush)win.Background).Color);
                var root = Assert.IsAssignableFrom<System.Windows.FrameworkElement>(win.Content);
                var compactPanel = Assert.IsAssignableFrom<System.Windows.FrameworkElement>(win.FindName("CompactGlassPanel"));
                var expandedPanel = Assert.IsAssignableFrom<System.Windows.FrameworkElement>(win.FindName("ExpandedGlassPanel"));

                foreach (string mode in new[] { ThemeService.DarkThemeName, ThemeService.LightThemeName })
                {
                    theme.SetTheme(mode);
                    win.SyncGlassTheme();

                    vm.IsCompactGlassMode = false;
                    root.Measure(new System.Windows.Size(440, 800));
                    root.Arrange(new System.Windows.Rect(0, 0, 440, root.DesiredSize.Height));
                    root.UpdateLayout();
                    Assert.Equal(System.Windows.Visibility.Collapsed, compactPanel.Visibility);
                    Assert.Equal(System.Windows.Visibility.Visible, expandedPanel.Visibility);
                    Assert.True(root.DesiredSize.Width <= 441.0);
                    Assert.True(expandedPanel.ActualHeight > 120, $"Expanded glass panel should exceed 120px (was {expandedPanel.ActualHeight})");

                    vm.IsCompactGlassMode = true;
                    root.InvalidateMeasure();
                    root.Measure(new System.Windows.Size(440, 800));
                    root.Arrange(new System.Windows.Rect(0, 0, 440, root.DesiredSize.Height));
                    root.UpdateLayout();
                    Assert.Equal(System.Windows.Visibility.Visible, compactPanel.Visibility);
                    Assert.Equal(System.Windows.Visibility.Collapsed, expandedPanel.Visibility);
                    Assert.True(compactPanel.ActualHeight > 25 && compactPanel.ActualHeight < 90,
                        $"Compact glass pill should stay slim (compact={compactPanel.ActualHeight}, root={root.ActualHeight})");
                }
            });
        }

        [Fact]
        public async Task Test65_TalkWithMe_TrilingualVoiceChatAndAutomationUx()
        {
            var mockIpc = new MockIpcClient { MockHindiAvailable = false };
            await mockIpc.ConnectAsync();

            // 1. ChatViewModel defaults to task automation mode & dispatches voice prompt cleanly
            var chat = new ChatViewModel(mockIpc, null, null, Path.Combine(Path.GetTempPath(), $"son_v65_chat_{Guid.NewGuid():N}.json"));
            Assert.Equal("task", chat.SelectedAgentMode);
            await chat.ToggleVoicePromptCommand.ExecuteAsync(null);
            Assert.Equal("task", mockIpc.LastChatAgentMode);

            // 2. VoiceViewModel supports EN-IN / Hinglish output and continuous Talk With Me toggle without breaking Hindi STT honesty
            var voice = new VoiceViewModel(mockIpc);
            await voice.RefreshCapabilitiesAndDevicesAsync();
            Assert.Contains("English (India / Hinglish Reply)", voice.LanguageChoices);
            voice.SelectedLanguage = "English (India / Hinglish Reply)";

            var holdTcs = new TaskCompletionSource<(bool, string, string)>();
            mockIpc.VoiceHoldTcs = holdTcs;
            var talkTask = voice.ToggleContinuousTalkCommand.ExecuteAsync(null);
            await Task.Delay(50);
            Assert.True(voice.IsContinuousConversation);

            // Stopping Talk With Me cancels cleanly
            await voice.ToggleContinuousTalkCommand.ExecuteAsync(null);
            holdTcs.TrySetCanceled();
            await talkTask;
            Assert.False(voice.IsContinuousConversation);

            await voice.RunQuickVoicePromptCommand.ExecuteAsync("Awaz 40% karo");
            Assert.Equal("task", mockIpc.LastChatAgentMode);

            // 3. AutomationViewModel creates durable AI routines from natural Hinglish/English text
            var autoVm = new AutomationViewModel(mockIpc);
            autoVm.NaturalRoutinePrompt = "Roz subah 9 baje CPU aur GPU check karo";
            await autoVm.CreateNaturalRoutineCommand.ExecuteAsync(null);
            Assert.Equal("automation", mockIpc.LastChatAgentMode);
            Assert.Equal(string.Empty, autoVm.NaturalRoutinePrompt);

            // 4. MiniCompanionViewModel enables AutoSpeakReplies for hands-free glass interaction
            var miniVm = new MiniCompanionViewModel(mockIpc, new MockScreenCaptureService());
            Assert.True(miniVm.AutoSpeakReplies);
            mockIpc.VoiceHoldTcs = null;
            await miniVm.ToggleVoiceCommand.ExecuteAsync(null);
            Assert.True(miniVm.HasResponse);

            // 5. STA visual layout integrity check for updated VoiceView & AutomationView
            V46UiTests.RunOnSta(() =>
            {
                V46UiTests.EnsureAppResourcesLoaded();
                foreach (var view in new System.Windows.FrameworkElement[]
                {
                    new VoiceView { DataContext = voice },
                    new AutomationView { DataContext = autoVm },
                })
                {
                    view.Measure(new System.Windows.Size(1280, 760));
                    view.Arrange(new System.Windows.Rect(0, 0, 1280, 760));
                    view.UpdateLayout();
                    Assert.True(view.DesiredSize.Width <= 1281.0);
                    Assert.True(view.ActualHeight > 0);
                }
            });
        }
    }
}
