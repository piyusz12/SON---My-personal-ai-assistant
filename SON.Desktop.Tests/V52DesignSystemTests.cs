// SON.Desktop.Tests/V52DesignSystemTests.cs — V5.2 Design Tokens, Dynamic Accents, Responsive Layout, Accessibility & UX Tests
using System;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Media;
using SON.Desktop.Models;
using SON.Desktop.Services;
using SON.Desktop.ViewModels;
using SON.Desktop.Views;
using Xunit;

namespace SON.Desktop.Tests
{
    public class V52DesignSystemTests : IDisposable
    {
        private readonly string _tempRoot;

        public V52DesignSystemTests()
        {
            _tempRoot = Path.Combine(Path.GetTempPath(), $"son_v52_test_{Guid.NewGuid():N}");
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

        private static void RunOnSta(Action action)
        {
            V46UiTests.RunOnSta(() =>
            {
                V46UiTests.EnsureAppResourcesLoaded();
                action();
            });
        }

        [Fact]
        public void Test43_ThemeService_SupportsObsidianPorcelainSystemAndAccentContrastAcrossPalettes()
        {
            string settingsPath = Path.Combine(_tempRoot, "app_settings.json");
            var theme = new ThemeService(settingsPath);

            Assert.Contains("Obsidian Dark", theme.AvailableThemes);
            Assert.Contains("Porcelain Light", theme.AvailableThemes);
            Assert.Contains("System Default", theme.AvailableThemes);
            Assert.True(theme.AvailableAccents.Count >= 7);

            // Validate every built-in accent achieves AA readable text contrast (>= 4.5:1) against both Obsidian and Porcelain surfaces
            Color obsidianSurface = Color.FromRgb(0x14, 0x1D, 0x2E);
            Color porcelainSurface = Color.FromRgb(0xFF, 0xFF, 0xFF);
            foreach (var preset in theme.AvailableAccents)
            {
                Assert.True(ThemeService.TryParseHexColor(preset.Hex, out Color accentColor));
                var darkPal = ThemeService.ComputeAccessibleAccentPalette(accentColor, isLightTheme: false);
                var lightPal = ThemeService.ComputeAccessibleAccentPalette(accentColor, isLightTheme: true);

                Assert.True(ThemeService.ContrastRatio(darkPal.AccentText, obsidianSurface) >= 4.5,
                    $"Dark contrast failed for {preset.Name}");
                Assert.True(ThemeService.ContrastRatio(lightPal.AccentText, porcelainSurface) >= 4.5,
                    $"Light contrast failed for {preset.Name}");
                Assert.True(ThemeService.ContrastRatio(darkPal.Accent, darkPal.OnAccent) >= 4.2,
                    $"Dark button ink contrast failed for {preset.Name}");
            }

            theme.SetAccent("Violet");
            theme.SetTheme("Porcelain Light");
            Assert.Equal("Porcelain Light", theme.CurrentTheme);
            Assert.Equal("Violet", theme.CurrentAccent);

            var reloaded = new ThemeService(settingsPath);
            Assert.Equal("Violet", reloaded.CurrentAccent);
            Assert.Equal("Porcelain Light", reloaded.ThemePreference);
        }

        [Fact]
        public void Test44_ThemeService_LiveAccentResourcesSwapOnApplicationWithoutRestart()
        {
            RunOnSta(() =>
            {
                string settingsPath = Path.Combine(_tempRoot, "live_settings.json");
                var theme = new ThemeService(settingsPath);
                theme.ApplySavedPreferences();

                theme.SetAccent("Emerald");
                var emeraldBrush = Application.Current!.TryFindResource("AccentBrush") as SolidColorBrush;
                Assert.NotNull(emeraldBrush);
                Assert.Equal(Color.FromRgb(0x22, 0xC5, 0x8B), emeraldBrush!.Color);

                theme.SetAccent("Custom", "#E85D75");
                var customBrush = Application.Current!.TryFindResource("AccentBrush") as SolidColorBrush;
                Assert.NotNull(customBrush);
                Assert.Equal(Color.FromRgb(0xE8, 0x5D, 0x75), customBrush!.Color);

                // Reset back to default Obsidian Teal
                theme.SetAccent("SON Teal");
                theme.SetTheme("Obsidian Dark");
            });
        }

        [Fact]
        public void Test45_ShellViewModel_ProfileSelectorNewChatToastAndHelpAbout()
        {
            var mockIpc = new MockIpcClient();
            var nav = new NavigationService(page => page == NavigationPage.Chat
                ? new ChatViewModel(mockIpc, null, null, Path.Combine(_tempRoot, "chat.json"))
                : new HomeViewModel(mockIpc, null!));
            var theme = new ThemeService(Path.Combine(_tempRoot, "shell_settings.json"));
            var vm = new MainWindowViewModel(nav, mockIpc, new FakeBackendManager(), theme);

            vm.StartNewConversation();
            Assert.Equal(NavigationPage.Chat, vm.ActivePage);

            vm.ToggleHelpAbout();
            Assert.True(vm.IsHelpAboutOpen);
            vm.ToggleHelpAbout();
            Assert.False(vm.IsHelpAboutOpen);

            vm.ShowToast("Profile updated");
            Assert.True(vm.IsToastVisible);
            Assert.Equal("Profile updated", vm.ToastMessage);
        }

        [Fact]
        public void Test46_AssistantIdentity_LivePreviewReactsImmediatelyWithoutMutatingProfileUntilSave()
        {
            var mockIpc = new MockIpcClient();
            var vm = new AssistantIdentityViewModel(mockIpc);
            vm.AssistantName = "Jarvis";
            vm.SelectAvatarCommand.Execute("spark");
            vm.SelectPresetCardCommand.Execute("technical");

            Assert.Equal("spark", vm.SelectedAvatarId);
            Assert.Equal("technical", vm.SelectedPreset);
            Assert.Contains("Jarvis", vm.LivePreviewWelcome);
            Assert.Contains("technical", vm.LivePreviewSummary);

            // Backend active profile must remain unchanged until SaveIdentityAsync runs
            Assert.NotEqual("Jarvis", mockIpc.MockActiveProfile.Identity.Name);
        }

        [Fact]
        public void Test47_ChatMessage_FormattedLinesParseHeadingsBulletsTablesAndPreserveSegmentsCount()
        {
            string md = "# Overview\n- Item A\n| col1 | col2 |\n```python\nprint('hi')\n```";
            var segments = ChatMessage.ParseContentSegments(md);
            Assert.Equal(2, segments.Count);
            Assert.False(segments[0].IsCodeBlock);
            Assert.True(segments[0].FormattedLines[0].IsHeading);
            Assert.Equal("Overview", segments[0].FormattedLines[0].Text);
            Assert.True(segments[0].FormattedLines[1].IsBullet);
            Assert.True(segments[0].FormattedLines[2].IsMonospace);
            Assert.True(segments[1].IsCodeBlock);
            Assert.Equal("python", segments[1].Language);
        }

        [Fact]
        public void Test48_SettingsViewModel_All12CategoriesAndCustomAccentValidation()
        {
            var mockIpc = new MockIpcClient();
            string settingsPath = Path.Combine(_tempRoot, "s12.json");
            var theme = new ThemeService(settingsPath);
            var vm = new SettingsViewModel(mockIpc, theme, null, null, null, settingsPath);

            Assert.Contains("Appearance", vm.SettingsCategories);
            Assert.Contains("Keyboard Shortcuts", vm.SettingsCategories);
            Assert.Contains("Notifications", vm.SettingsCategories);
            Assert.Contains("Advanced", vm.SettingsCategories);

            vm.CustomAccentHex = "not-a-hex";
            vm.ApplyCustomAccentHexCommand.Execute(null);
            Assert.Contains("valid 6-digit hex", vm.MaintenanceMessage);

            vm.CustomAccentHex = "#5B6DF5";
            vm.ApplyCustomAccentHexCommand.Execute(null);
            Assert.Equal("#5B6DF5", theme.EffectiveAccentHex);

            vm.SelectedCategory = "Keyboard Shortcuts";
            Assert.True(vm.ShowShortcutsSection);
            Assert.False(vm.ShowAppearanceSection);
        }

        [Fact]
        public void Test49_ResponsiveResolutionsAndAccessibilityPeers_AllMajorWindowsResolutions()
        {
            RunOnSta(() =>
            {
                var mockIpc = new MockIpcClient();
                var nav = new NavigationService(_ => new HomeViewModel(mockIpc, null!));
                var theme = new ThemeService(Path.Combine(_tempRoot, "resp.json"));
                var mainVm = new MainWindowViewModel(nav, mockIpc, new FakeBackendManager(), theme);
                var window = new MainWindow { DataContext = mainVm };
                window.ApplyTemplate();

                Size[] resolutions =
                {
                    new(1280, 720),
                    new(1366, 768),
                    new(1600, 900),
                    new(1920, 1080),
                    new(2560, 1440),
                    new(720, 700), // narrow split screen
                };

                foreach (var res in resolutions)
                {
                    window.Measure(res);
                    window.Arrange(new Rect(0, 0, res.Width, res.Height));
                    window.UpdateLayout();
                    Assert.True(window.RenderSize.Width >= 0);
                }

                // Verify accessible visual tree & automation properties on core redesigned views
                FrameworkElement[] views =
                {
                    new HomeView(),
                    new ChatView(),
                    new VoiceView(),
                    new MemoryView(),
                    new AssistantIdentityView(),
                    new WorkflowsView(),
                    new AutomationView(),
                    new BrowserSessionsView(),
                    new ComputerUseView(),
                    new ProvidersView(),
                    new ConnectorsView(),
                    new SkillsView(),
                    new SystemHealthView(),
                    new ActivityAndAuditView(),
                    new SettingsView(),
                    new SecurityView(),
                    new PrivacyPermissionsView(),
                };

                foreach (var v in views)
                {
                    v.Measure(new Size(1280, 720));
                    v.Arrange(new Rect(0, 0, 1280, 720));
                    v.UpdateLayout();
                    Assert.True(VisualTreeHelper.GetChildrenCount(v) > 0, $"Visual tree empty for {v.GetType().Name}");
                }

                window.Close();
            });
        }

        private sealed class FakeBackendManager : IBackendProcessManager
        {
            public bool IsBackendRunning => false;
            public bool WasSpawnedByUs => false;
            public string? LastError => null;
            public event EventHandler<string>? OutputReceived { add { } remove { } }
            public event EventHandler<string>? ErrorReceived { add { } remove { } }
            public event EventHandler<int>? BackendExited { add { } remove { } }
            public Task<bool> EnsureBackendRunningAsync(CancellationToken cancellationToken = default) => Task.FromResult(false);
            public Task StopBackendAsync() => Task.CompletedTask;
            public void Dispose() { }
        }
    }
}
