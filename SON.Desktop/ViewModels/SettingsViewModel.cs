// SON.Desktop/ViewModels/SettingsViewModel.cs — Structured 11-Category Preferences & Persistence ViewModel
using System;
using System.Collections.ObjectModel;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public partial class SettingsViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly IThemeService? _themeService;
        private readonly INavigationService? _navigationService;
        private readonly TrayService? _trayService;
        private readonly IConfirmationService? _confirmationService;
        private readonly string _settingsFilePath;
        private bool _isLoadingSettings;

        [ObservableProperty] private string selectedCategory = "All";
        [ObservableProperty] private string selectedTheme = "Obsidian Dark";
        [ObservableProperty] private bool reducedMotion = false;
        [ObservableProperty] private string selectedFontScale = "Standard";
        [ObservableProperty] private string ipcPipeName = @"\\.\pipe\son_desktop_ipc";
        [ObservableProperty] private string selectedModel = "llama3.2:latest";
        [ObservableProperty] private string selectedRuntimeMode = "Auto";
        [ObservableProperty] private string runtimeGovernorSummary = "Adaptive governor: Auto";
        [ObservableProperty] private string ollamaHost = "http://localhost:11434";
        [ObservableProperty] private bool launchOnStartup = StartupManager.IsStartAtLoginEnabled();
        [ObservableProperty] private bool continueRunningInTray = true;
        [ObservableProperty] private bool hardwareAccelEnabled = true;
        [ObservableProperty] private bool privacyRedactionEnabled = true;
        [ObservableProperty] private string dataDirectoryPath = SonPaths.DataDirectory;
        [ObservableProperty] private string logsDirectoryPath = SonPaths.LogsDirectory;
        [ObservableProperty] private string screenshotsDirectoryPath = SonPaths.ScreenshotsDirectory;
        [ObservableProperty] private string hardwareSpecs = "AMD Ryzen 7 7840HS (16 Threads) | NVIDIA RTX 4060 Laptop GPU (8 GB VRAM) | 16 GB RAM";
        [ObservableProperty] private string appVersion = "SON Desktop V4.6 (Rust + .NET 8 WPF)";
        [ObservableProperty] private string backendStatus = "Checking...";
        [ObservableProperty] private string maintenanceMessage = string.Empty;

        public bool ShowGeneralSection => SelectedCategory is "All" or "General";
        public bool ShowAppearanceSection => SelectedCategory is "All" or "Appearance";
        public bool ShowModelsSection => SelectedCategory is "All" or "Models and Inference" or "Performance";
        public bool ShowDomainLinksSection => SelectedCategory is "All" or "Voice" or "Vision and Privacy" or "Memory" or "Automation" or "Security";
        public bool ShowStorageDiagnosticsSection => SelectedCategory is "All" or "Storage" or "Diagnostics";

        partial void OnSelectedCategoryChanged(string value)
        {
            OnPropertyChanged(nameof(ShowGeneralSection));
            OnPropertyChanged(nameof(ShowAppearanceSection));
            OnPropertyChanged(nameof(ShowModelsSection));
            OnPropertyChanged(nameof(ShowDomainLinksSection));
            OnPropertyChanged(nameof(ShowStorageDiagnosticsSection));
        }

        public string StartupDisclosure => StartupManager.DisclosureText;

        public ObservableCollection<string> SettingsCategories { get; } = new()
        {
            "All",
            "General",
            "Appearance",
            "Models and Inference",
            "Voice",
            "Vision and Privacy",
            "Memory",
            "Automation",
            "Performance",
            "Security",
            "Storage",
            "Diagnostics"
        };

        public ObservableCollection<string> AvailableThemes { get; } = new()
        {
            "Obsidian Dark",
            "Porcelain Light",
        };

        public ObservableCollection<string> AvailableFontScales { get; } = new()
        {
            "Compact",
            "Standard",
            "Comfortable",
        };

        public ObservableCollection<string> AvailableModels { get; } = new()
        {
            "llama3.2:latest",
            "qwen3-vl:8b",
            "nomic-embed-text:latest",
        };

        public ObservableCollection<string> AvailableRuntimeModes { get; } = new()
        {
            "Auto",
            "Balanced",
            "Performance",
            "BatterySaver",
        };

        public SettingsViewModel(
            IIpcClient ipcClient,
            IThemeService? themeService = null,
            INavigationService? navigationService = null,
            TrayService? trayService = null,
            IConfirmationService? confirmationService = null,
            string? settingsPath = null)
        {
            _ipcClient = ipcClient;
            _themeService = themeService;
            _navigationService = navigationService;
            _trayService = trayService;
            _confirmationService = confirmationService;
            _settingsFilePath = settingsPath ?? Path.Combine(SonPaths.DataDirectory, "app_settings.json");

            if (_trayService != null)
            {
                continueRunningInTray = _trayService.ContinueRunningInTray;
            }

            _isLoadingSettings = true;
            LoadSettings();
            if (_themeService != null)
            {
                selectedTheme = _themeService.CurrentTheme;
                reducedMotion = _themeService.ReducedMotion;
                selectedFontScale = _themeService.FontScale;
            }
            _isLoadingSettings = false;
        }

        partial void OnSelectedThemeChanged(string value)
        {
            if (_isLoadingSettings) return;
            _themeService?.SetTheme(value);
            SaveSettings();
        }

        partial void OnReducedMotionChanged(bool value)
        {
            if (_isLoadingSettings) return;
            _themeService?.SetReducedMotion(value);
            SaveSettings();
        }

        partial void OnSelectedFontScaleChanged(string value)
        {
            if (_isLoadingSettings) return;
            _themeService?.SetFontScale(value);
            SaveSettings();
        }

        partial void OnContinueRunningInTrayChanged(bool value)
        {
            if (_trayService != null)
            {
                _trayService.ContinueRunningInTray = value;
            }
            if (!_isLoadingSettings) SaveSettings();
        }

        partial void OnLaunchOnStartupChanged(bool value)
        {
            if (_isLoadingSettings) return;
            var (ok, msg) = StartupManager.SetStartAtLogin(value);
            MaintenanceMessage = msg;
            if (!ok)
            {
                _isLoadingSettings = true;
                LaunchOnStartup = StartupManager.IsStartAtLoginEnabled();
                _isLoadingSettings = false;
            }
            SaveSettings();
        }

        partial void OnSelectedModelChanged(string value)
        {
            if (_isLoadingSettings) return;
            SaveSettings();
            if (_ipcClient.IsConnected && !string.IsNullOrWhiteSpace(value))
            {
                _ = _ipcClient.SetActiveModelAsync(value);
            }
        }

        partial void OnSelectedRuntimeModeChanged(string value)
        {
            if (_isLoadingSettings) return;
            SaveSettings();
            if (_ipcClient.IsConnected && !string.IsNullOrWhiteSpace(value))
            {
                _ = SyncRuntimeModeAsync(value);
            }
        }

        private async Task SyncRuntimeModeAsync(string mode)
        {
            var st = await _ipcClient.SetRuntimeModeAsync(NormalizeRuntimeModeKey(mode));
            if (st != null)
            {
                RuntimeGovernorSummary = $"Mode: {st.Limits.EffectiveMode} (requested: {st.Limits.ConfiguredMode}) | Pressure: {st.Limits.PressureState} | Poll: {st.Limits.BackgroundPollingIntervalMs}ms";
            }
        }

        private static string NormalizeRuntimeModeKey(string uiMode) => uiMode switch
        {
            "BatterySaver" => "battery_saver",
            "Performance" => "performance",
            "Balanced" => "balanced",
            _ => "auto"
        };

        private static string DisplayRuntimeModeKey(string? backendMode) => backendMode switch
        {
            "battery_saver" => "BatterySaver",
            "performance" => "Performance",
            "balanced" => "Balanced",
            _ => "Auto"
        };

        private void SaveSettings()
        {
            try
            {
                string? dir = Path.GetDirectoryName(_settingsFilePath);
                if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);

                var json = JsonSerializer.Serialize(new
                {
                    DefaultModel = SelectedModel,
                    Theme = ThemeService.NormalizeThemeName(SelectedTheme),
                    ReducedMotion = ReducedMotion,
                    FontScale = ThemeService.NormalizeFontScale(SelectedFontScale),
                    OllamaHost = OllamaHost,
                    LaunchOnStartup = LaunchOnStartup,
                    ContinueInTray = ContinueRunningInTray,
                    RuntimeMode = NormalizeRuntimeModeKey(SelectedRuntimeMode)
                }, new JsonSerializerOptions { WriteIndented = true });
                File.WriteAllText(_settingsFilePath, json);
            }
            catch { }
        }

        private void LoadSettings()
        {
            try
            {
                if (!File.Exists(_settingsFilePath)) return;
                using var doc = JsonDocument.Parse(File.ReadAllText(_settingsFilePath));
                var root = doc.RootElement;
                if (root.TryGetProperty("DefaultModel", out var mp) && mp.GetString() is string m && !string.IsNullOrWhiteSpace(m))
                    SelectedModel = m;
                if (root.TryGetProperty("Theme", out var tp) && tp.GetString() is string ts && !string.IsNullOrWhiteSpace(ts))
                    SelectedTheme = ThemeService.NormalizeThemeName(ts);
                if (root.TryGetProperty("ReducedMotion", out var rmp) && (rmp.ValueKind == JsonValueKind.True || rmp.ValueKind == JsonValueKind.False))
                    ReducedMotion = rmp.GetBoolean();
                if (root.TryGetProperty("FontScale", out var fsp) && fsp.GetString() is string fss)
                    SelectedFontScale = ThemeService.NormalizeFontScale(fss);
                if (root.TryGetProperty("ContinueInTray", out var ctp) && (ctp.ValueKind == JsonValueKind.True || ctp.ValueKind == JsonValueKind.False))
                    ContinueRunningInTray = ctp.GetBoolean();
                if (root.TryGetProperty("RuntimeMode", out var modeProp) && modeProp.GetString() is string rm && !string.IsNullOrWhiteSpace(rm))
                    SelectedRuntimeMode = DisplayRuntimeModeKey(rm);
            }
            catch { }
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            BackendStatus = _ipcClient.IsConnected ? "Connected (Authenticated Named Pipe)" : "Disconnected";
            if (!string.IsNullOrEmpty(_ipcClient.ActiveModel))
            {
                _isLoadingSettings = true;
                SelectedModel = _ipcClient.ActiveModel;
                _isLoadingSettings = false;
            }
            if (_ipcClient.IsConnected)
            {
                _ = RefreshLivePreferencesDataAsync();
            }
        }

        private async Task RefreshLivePreferencesDataAsync()
        {
            var models = await _ipcClient.ListModelsAsync();
            if (models != null && models.Models.Count > 0)
            {
                AvailableModels.Clear();
                foreach (var m in models.Models) AvailableModels.Add(m);
            }

            var st = await _ipcClient.GetRuntimeStatusAsync();
            if (st != null)
            {
                _isLoadingSettings = true;
                SelectedRuntimeMode = DisplayRuntimeModeKey(st.Limits.ConfiguredMode);
                _isLoadingSettings = false;
                RuntimeGovernorSummary = $"Mode: {st.Limits.EffectiveMode} (requested: {st.Limits.ConfiguredMode}) | Pressure: {st.Limits.PressureState} | Workflows<= {st.Limits.MaxConcurrentWorkflows} | Inference<= {st.Limits.MaxConcurrentInference}";
            }
        }

        [RelayCommand]
        public async Task TestConnectionAsync()
        {
            BackendStatus = "Testing Named Pipe IPC connection...";
            try
            {
                if (!_ipcClient.IsConnected)
                {
                    await _ipcClient.ConnectAsync();
                }
                BackendStatus = _ipcClient.IsConnected
                    ? "Verified: Native Rust Backend & PolicyEngine reachable."
                    : "Unavailable: Named Pipe backend did not respond.";
            }
            catch (Exception ex)
            {
                BackendStatus = $"Connection test error: {ex.Message}";
            }
        }

        [RelayCommand]
        public async Task ClearCaptureCacheAsync()
        {
            if (_confirmationService != null)
            {
                bool ok = await _confirmationService.ConfirmAsync(
                    "Clear Screenshot & Capture Cache",
                    $"Delete cached local screenshots in '{ScreenshotsDirectoryPath}'? Core databases and logs will not be modified.",
                    "Clear Captures",
                    isDanger: true);
                if (!ok) return;
            }

            try
            {
                int removed = 0;
                if (Directory.Exists(ScreenshotsDirectoryPath))
                {
                    foreach (var file in Directory.GetFiles(ScreenshotsDirectoryPath))
                    {
                        if (Path.GetFileName(file).Equals(".gitkeep", StringComparison.OrdinalIgnoreCase)) continue;
                        File.Delete(file);
                        removed++;
                    }
                }
                MaintenanceMessage = $"Cleared {removed} cached capture file(s).";
            }
            catch (Exception ex)
            {
                MaintenanceMessage = $"Cache clear error: {ex.Message}";
            }
        }

        [RelayCommand]
        public void OpenDiagnosticsPage() => _navigationService?.NavigateTo(NavigationPage.SystemHealth);

        [RelayCommand]
        public void OpenModelsPage() => _navigationService?.NavigateTo(NavigationPage.Models);

        [RelayCommand]
        public void OpenSecurityPage() => _navigationService?.NavigateTo(NavigationPage.Security);

        [RelayCommand]
        public void OpenVoicePage() => _navigationService?.NavigateTo(NavigationPage.Voice);

        [RelayCommand]
        public void OpenVisionPage() => _navigationService?.NavigateTo(NavigationPage.Vision);

        [RelayCommand]
        public void OpenMemoryPage() => _navigationService?.NavigateTo(NavigationPage.Memory);

        [RelayCommand]
        public void OpenAutomationPage() => _navigationService?.NavigateTo(NavigationPage.Automation);
    }
}
