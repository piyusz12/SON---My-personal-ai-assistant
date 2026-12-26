// SON.Desktop/ViewModels/SettingsViewModel.cs — Structured 11-Category Preferences & Persistence ViewModel
//
// Architectural role in SON.Desktop:
//   - Exposes user preferences across Appearance (theme, font scale, reduced motion via IThemeService),
//     Runtime & Models (Ollama model selection, Adaptive Resource Governor mode via IPC), Windows startup/tray,
//     storage paths, and capture-cache maintenance (gated by IConfirmationService).
//   - Guards programmatic property hydration with `_isLoadingSettings` so loading from `app_settings.json`
//     or backend IPC does not trigger redundant disk writes or IPC mutations.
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
    /// <summary>
    /// ViewModel for categorized application settings, persisted JSON preferences, and runtime governor mode syncing.
    /// </summary>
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
        [ObservableProperty] private string selectedAccent = "SON Teal";
        [ObservableProperty] private string customAccentHex = "#35D6C4";
        [ObservableProperty] private bool reducedMotion = false;
        [ObservableProperty] private string selectedFontScale = "Standard";
        [ObservableProperty] private string ipcPipeName = @"\\.\pipe\son_desktop_ipc";
        [ObservableProperty] private string selectedModel = "qwen3.5:4b";
        [ObservableProperty] private string selectedRuntimeMode = "Auto";
        [ObservableProperty] private string runtimeGovernorSummary = "Adaptive governor: Auto";
        [ObservableProperty] private string ollamaHost = "http://localhost:11434";
        [ObservableProperty] private bool launchOnStartup = StartupManager.IsStartAtLoginEnabled();
        [ObservableProperty] private bool continueRunningInTray = true;
        [ObservableProperty] private bool hardwareAccelEnabled = true;
        [ObservableProperty] private bool privacyRedactionEnabled = true;
        [ObservableProperty] private bool enterSendsChat = true;
        [ObservableProperty] private bool showChatTimestamps = true;
        [ObservableProperty] private bool notifyOnApprovals = true;
        [ObservableProperty] private bool notifyOnRoutineCompletion = true;
        [ObservableProperty] private string dataDirectoryPath = SonPaths.DataDirectory;
        [ObservableProperty] private string logsDirectoryPath = SonPaths.LogsDirectory;
        [ObservableProperty] private string screenshotsDirectoryPath = SonPaths.ScreenshotsDirectory;
        [ObservableProperty] private string hardwareSpecs = "Detecting local hardware telemetry...";
        [ObservableProperty] private string appVersion = "SON — Sentient Operating Nexus V6.0 (.NET 8 WPF + Local Rust Core)";
        [ObservableProperty] private string backendStatus = "Checking...";
        [ObservableProperty] private string maintenanceMessage = string.Empty;

        public bool ShowAppearanceSection => SelectedCategory is "All" or "Appearance";
        public bool ShowIdentitySection => SelectedCategory is "All" or "Assistant Identity";
        public bool ShowGeneralSection => SelectedCategory is "All" or "General";
        public bool ShowChatSection => SelectedCategory is "All" or "Chat";
        public bool ShowModelsSection => SelectedCategory is "All" or "Providers" or "Models and Inference" or "Performance";
        public bool ShowDomainLinksSection => SelectedCategory is "All" or "Voice" or "Privacy" or "Connectors" or "Vision and Privacy" or "Memory" or "Automation" or "Security";
        public bool ShowNotificationsSection => SelectedCategory is "All" or "Notifications";
        public bool ShowShortcutsSection => SelectedCategory is "All" or "Keyboard Shortcuts";
        public bool ShowStorageDiagnosticsSection => SelectedCategory is "All" or "Storage" or "Diagnostics" or "Advanced";

        partial void OnSelectedCategoryChanged(string value)
        {
            OnPropertyChanged(nameof(ShowAppearanceSection));
            OnPropertyChanged(nameof(ShowIdentitySection));
            OnPropertyChanged(nameof(ShowGeneralSection));
            OnPropertyChanged(nameof(ShowChatSection));
            OnPropertyChanged(nameof(ShowModelsSection));
            OnPropertyChanged(nameof(ShowDomainLinksSection));
            OnPropertyChanged(nameof(ShowNotificationsSection));
            OnPropertyChanged(nameof(ShowShortcutsSection));
            OnPropertyChanged(nameof(ShowStorageDiagnosticsSection));
        }

        public string StartupDisclosure => StartupManager.DisclosureText;

        public ObservableCollection<string> SettingsCategories { get; } = new()
        {
            "All",
            "Appearance",
            "Assistant Identity",
            "General",
            "Chat",
            "Voice",
            "Providers",
            "Privacy",
            "Connectors",
            "Notifications",
            "Keyboard Shortcuts",
            "Storage",
            "Advanced"
        };

        public ObservableCollection<string> AvailableThemes { get; } = new()
        {
            "Obsidian Dark",
            "Porcelain Light",
            "System Default",
        };

        public ObservableCollection<AccentPresetOption> AvailableAccents { get; } = new();

        public ObservableCollection<string> AvailableFontScales { get; } = new()
        {
            "Compact",
            "Standard",
            "Comfortable",
        };

        public ObservableCollection<string> AvailableModels { get; } = new()
        {
            "qwen3.5:4b",
            "mimo-v2.6",
            "Qwen3:8b",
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

        /// <summary>Loads settings from disk and initializes theme/tray state without firing change side effects.</summary>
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
                selectedTheme = _themeService.ThemePreference;
                selectedAccent = _themeService.CurrentAccent;
                customAccentHex = _themeService.CustomAccentHex;
                reducedMotion = _themeService.ReducedMotion;
                selectedFontScale = _themeService.FontScale;
                foreach (var ac in _themeService.AvailableAccents) AvailableAccents.Add(ac);
                _themeService.PreferencesChanged += (_, _) => UiThread.Run(SyncFromThemeService);
            }
            else
            {
                AvailableAccents.Add(new AccentPresetOption("SON Teal", "#35D6C4", "Signature balanced teal"));
                AvailableAccents.Add(new AccentPresetOption("Electric Blue", "#2867E8", "Crisp Windows primary blue"));
                AvailableAccents.Add(new AccentPresetOption("Violet", "#8B7CFF", "Reflective studio violet"));
            }
            _isLoadingSettings = false;
        }

        partial void OnSelectedThemeChanged(string value)
        {
            if (_isLoadingSettings) return;
            _themeService?.SetTheme(value);
            SaveSettings();
        }

        partial void OnSelectedAccentChanged(string value)
        {
            if (_isLoadingSettings) return;
            _themeService?.SetAccent(value, CustomAccentHex);
            SaveSettings();
        }

        [RelayCommand]
        public void SelectAccent(string? accentName)
        {
            if (string.IsNullOrWhiteSpace(accentName)) return;
            SelectedAccent = accentName;
        }

        [RelayCommand]
        public void ApplyCustomAccentHex()
        {
            if (!ThemeService.TryParseHexColor(CustomAccentHex, out _))
            {
                MaintenanceMessage = "Please enter a valid 6-digit hex color (e.g., #35D6C4).";
                return;
            }
            _isLoadingSettings = true;
            SelectedAccent = ThemeService.CustomAccentName;
            _isLoadingSettings = false;
            _themeService?.SetAccent(ThemeService.CustomAccentName, CustomAccentHex);
            SaveSettings();
            MaintenanceMessage = $"Applied custom accent color {CustomAccentHex}.";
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

        private static string MigrateLegacyModelName(string model)
        {
            string trimmed = model.Trim();
            if (string.Equals(trimmed, "llama3.2:latest", StringComparison.OrdinalIgnoreCase)
                || string.Equals(trimmed, "llama3.2", StringComparison.OrdinalIgnoreCase))
            {
                return "qwen3.5:4b";
            }
            if (string.Equals(trimmed, "qwen2.5-coder:7b", StringComparison.OrdinalIgnoreCase)
                || string.Equals(trimmed, "qwen2.5-coder", StringComparison.OrdinalIgnoreCase))
            {
                return "mimo-v2.6";
            }
            return trimmed;
        }

        private static string DisplayRuntimeModeKey(string? backendMode) => backendMode switch
        {
            "battery_saver" => "BatterySaver",
            "performance" => "Performance",
            "balanced" => "Balanced",
            _ => "Auto"
        };

        /// <summary>Merges updated UI settings into <c>app_settings.json</c> while preserving unrelated keys.</summary>
        private void SaveSettings()
        {
            try
            {
                string? dir = Path.GetDirectoryName(_settingsFilePath);
                if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);

                var map = new Dictionary<string, object?>(StringComparer.Ordinal);
                if (File.Exists(_settingsFilePath))
                {
                    try
                    {
                        var existing = JsonSerializer.Deserialize<Dictionary<string, JsonElement>>(File.ReadAllText(_settingsFilePath));
                        if (existing != null)
                        {
                            foreach (var kv in existing) map[kv.Key] = kv.Value;
                        }
                    }
                    catch { }
                }

                map["DefaultModel"] = SelectedModel;
                map["Theme"] = ThemeService.NormalizeThemePreference(SelectedTheme);
                map["AccentColorName"] = SelectedAccent;
                map["CustomAccentHex"] = CustomAccentHex;
                map["ReducedMotion"] = ReducedMotion;
                map["FontScale"] = ThemeService.NormalizeFontScale(SelectedFontScale);
                map["EnterSendsChat"] = EnterSendsChat;
                map["ShowChatTimestamps"] = ShowChatTimestamps;
                map["NotifyOnApprovals"] = NotifyOnApprovals;
                map["NotifyOnRoutineCompletion"] = NotifyOnRoutineCompletion;
                map["OllamaHost"] = OllamaHost;
                map["LaunchOnStartup"] = LaunchOnStartup;
                map["ContinueInTray"] = ContinueRunningInTray;
                map["RuntimeMode"] = NormalizeRuntimeModeKey(SelectedRuntimeMode);

                var json = JsonSerializer.Serialize(map, new JsonSerializerOptions { WriteIndented = true });
                File.WriteAllText(_settingsFilePath, json);
            }
            catch { }
        }

        /// <summary>Reads persisted preferences from <c>app_settings.json</c> with safe defaults on missing/corrupt files.</summary>
        private void LoadSettings()
        {
            try
            {
                if (!File.Exists(_settingsFilePath)) return;
                using var doc = JsonDocument.Parse(File.ReadAllText(_settingsFilePath));
                var root = doc.RootElement;
                if (root.TryGetProperty("DefaultModel", out var mp) && mp.GetString() is string m && !string.IsNullOrWhiteSpace(m))
                    SelectedModel = MigrateLegacyModelName(m);
                if (root.TryGetProperty("Theme", out var tp) && tp.GetString() is string ts && !string.IsNullOrWhiteSpace(ts))
                    SelectedTheme = ThemeService.NormalizeThemePreference(ts);
                if (root.TryGetProperty("AccentColorName", out var acp) && acp.GetString() is string acs && !string.IsNullOrWhiteSpace(acs))
                    SelectedAccent = ThemeService.NormalizeAccentName(acs);
                if (root.TryGetProperty("CustomAccentHex", out var cxp) && cxp.GetString() is string cxs && ThemeService.TryParseHexColor(cxs, out _))
                    CustomAccentHex = cxs;
                if (root.TryGetProperty("EnterSendsChat", out var esc) && (esc.ValueKind == JsonValueKind.True || esc.ValueKind == JsonValueKind.False))
                    EnterSendsChat = esc.GetBoolean();
                if (root.TryGetProperty("ShowChatTimestamps", out var sct) && (sct.ValueKind == JsonValueKind.True || sct.ValueKind == JsonValueKind.False))
                    ShowChatTimestamps = sct.GetBoolean();
                if (root.TryGetProperty("ReducedMotion", out var rmp) && (rmp.ValueKind == JsonValueKind.True || rmp.ValueKind == JsonValueKind.False))
                    ReducedMotion = rmp.GetBoolean();
                if (root.TryGetProperty("FontScale", out var fsp) && fsp.GetString() is string fss)
                    SelectedFontScale = ThemeService.NormalizeFontScale(fss);
                if (root.TryGetProperty("OllamaHost", out var ohp) && ohp.GetString() is string oh && !string.IsNullOrWhiteSpace(oh))
                    OllamaHost = oh;
                if (root.TryGetProperty("ContinueInTray", out var ctp) && (ctp.ValueKind == JsonValueKind.True || ctp.ValueKind == JsonValueKind.False))
                    ContinueRunningInTray = ctp.GetBoolean();
                if (root.TryGetProperty("RuntimeMode", out var modeProp) && modeProp.GetString() is string rm && !string.IsNullOrWhiteSpace(rm))
                    SelectedRuntimeMode = DisplayRuntimeModeKey(rm);
            }
            catch { }
        }

        /// <summary>Refreshes backend connection status, available models, and live runtime limits on navigation.</summary>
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

        private void SyncFromThemeService()
        {
            if (_themeService == null) return;
            _isLoadingSettings = true;
            try
            {
                SelectedTheme = _themeService.ThemePreference;
                SelectedAccent = _themeService.CurrentAccent;
                CustomAccentHex = _themeService.CustomAccentHex;
                ReducedMotion = _themeService.ReducedMotion;
                SelectedFontScale = _themeService.FontScale;
            }
            finally
            {
                _isLoadingSettings = false;
            }
        }

        private async Task RefreshLivePreferencesDataAsync()
        {
            try
            {
                var models = await _ipcClient.ListModelsAsync();
                var st = await _ipcClient.GetRuntimeStatusAsync();
                var tel = await _ipcClient.GetTelemetryAsync();
                UiThread.Run(() =>
                {
                    if (models != null && models.Models.Count > 0)
                    {
                        AvailableModels.Clear();
                        foreach (var m in models.Models) AvailableModels.Add(m);
                    }

                    if (st != null)
                    {
                        _isLoadingSettings = true;
                        SelectedRuntimeMode = DisplayRuntimeModeKey(st.Limits.ConfiguredMode);
                        _isLoadingSettings = false;
                        RuntimeGovernorSummary = $"Mode: {st.Limits.EffectiveMode} (requested: {st.Limits.ConfiguredMode}) | Pressure: {st.Limits.PressureState} | Workflows<= {st.Limits.MaxConcurrentWorkflows} | Inference<= {st.Limits.MaxConcurrentInference}";
                    }

                    if (tel != null && tel.RamTotalBytes > 0)
                    {
                        string gpuPart = tel.VramTotalBytes > 0
                            ? $"GPU VRAM {tel.VramUsedGb:F1} / {tel.VramTotalGb:F1} GB ({tel.GpuPercent:F0}%)"
                            : "No discrete GPU VRAM reported";
                        HardwareSpecs = $"{Environment.ProcessorCount} Logical CPUs | {tel.RamTotalGb:F1} GB RAM | {gpuPart} | Ollama: {(tel.OllamaActive ? "Active" : "Offline")}";
                    }
                });
            }
            catch { }
        }

        /// <summary>Runs an on-demand Named Pipe connection and handshake verification.</summary>
        [RelayCommand]
        public async Task TestConnectionAsync()
        {
            BackendStatus = "Testing Named Pipe IPC connection...";
            try
            {
                if (!_ipcClient.IsConnected && !await _ipcClient.ConnectAsync())
                {
                    BackendStatus = "Unavailable: Named Pipe backend did not respond.";
                    return;
                }
                var hs = await _ipcClient.HandshakeAsync();
                BackendStatus = hs != null && string.Equals(hs.Status, "AUTHENTICATED", StringComparison.Ordinal)
                    ? "Verified: Native Rust Backend & PolicyEngine authenticated."
                    : $"Handshake Failed: {hs?.Error ?? hs?.Status ?? "Unauthorized"}";
            }
            catch (Exception ex)
            {
                BackendStatus = $"Connection test error: {ex.Message}";
            }
        }

        /// <summary>Prompts for confirmation and deletes cached PNG screenshots from <see cref="ScreenshotsDirectoryPath"/>.</summary>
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

        [RelayCommand]
        public void OpenIdentityPage() => _navigationService?.NavigateTo(NavigationPage.AssistantIdentity);

        [RelayCommand]
        public void OpenProvidersPage() => _navigationService?.NavigateTo(NavigationPage.Providers);

        [RelayCommand]
        public void OpenPrivacyPage() => _navigationService?.NavigateTo(NavigationPage.PrivacyPermissions);

        [RelayCommand]
        public void OpenConnectorsPage() => _navigationService?.NavigateTo(NavigationPage.Connectors);
    }
}
