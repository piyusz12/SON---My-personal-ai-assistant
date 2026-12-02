// SON.Desktop/ViewModels/SettingsViewModel.cs — Application Settings ViewModel
using System;
using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public partial class SettingsViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;

        [ObservableProperty]
        private string selectedTheme = "Midnight Dark (Default)";

        [ObservableProperty]
        private string ipcPipeName = @"\\.\pipe\son_desktop_ipc";

        [ObservableProperty]
        private string selectedModel = "llama3.2:latest";

        [ObservableProperty]
        private string selectedRuntimeMode = "Auto";

        [ObservableProperty]
        private string runtimeGovernorSummary = "Adaptive governor: Auto (loading...)";

        [ObservableProperty]
        private string ollamaHost = "http://localhost:11434";

        [ObservableProperty]
        private bool launchOnStartup = false;

        [ObservableProperty]
        private bool hardwareAccelEnabled = true;

        [ObservableProperty]
        private string hardwareSpecs = "AMD Ryzen 7 7840HS (16 Threads) | NVIDIA GeForce RTX 4060 Laptop GPU (8GB VRAM) | 16GB DDR5 RAM";

        [ObservableProperty]
        private string appVersion = "SON Desktop v3.0.0 (Phase 1 LTS)";

        [ObservableProperty]
        private string backendStatus = "Checking...";

        public ObservableCollection<string> AvailableThemes { get; } = new()
        {
            "Midnight Dark (Default)",
            "Slate Dark",
            "OLED Black",
        };

        public ObservableCollection<string> AvailableModels { get; } = new()
        {
            "llama3.2:latest",
            "llama3.1:latest",
            "Qwen3:8b",
            "qwen2.5-coder:7b",
            "deepseek-r1:8b",
            "qwen3-vl:8b",
            "llama3.2-vision:latest",
        };

        public ObservableCollection<string> AvailableRuntimeModes { get; } = new()
        {
            "Auto",
            "Balanced",
            "Performance",
            "BatterySaver",
        };

        private bool _isLoadingSettings;

        public SettingsViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
            _isLoadingSettings = true;
            LoadSettings();
            _isLoadingSettings = false;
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

        partial void OnSelectedThemeChanged(string value)
        {
            SaveSettings();
        }

        private static string GetSettingsFilePath()
        {
            return System.IO.Path.Combine(SonPaths.DataDirectory, "app_settings.json");
        }

        private void SaveSettings()
        {
            try
            {
                var file = GetSettingsFilePath();
                var json = System.Text.Json.JsonSerializer.Serialize(new
                {
                    DefaultModel = SelectedModel,
                    Theme = SelectedTheme,
                    OllamaHost = OllamaHost,
                    LaunchOnStartup = LaunchOnStartup,
                    RuntimeMode = NormalizeRuntimeModeKey(SelectedRuntimeMode)
                }, new System.Text.Json.JsonSerializerOptions { WriteIndented = true });
                System.IO.File.WriteAllText(file, json);
            }
            catch { }
        }

        private void LoadSettings()
        {
            try
            {
                var file = GetSettingsFilePath();
                if (System.IO.File.Exists(file))
                {
                    var text = System.IO.File.ReadAllText(file);
                    using var doc = System.Text.Json.JsonDocument.Parse(text);
                    if (doc.RootElement.TryGetProperty("DefaultModel", out var modelProp) && modelProp.GetString() is string m && !string.IsNullOrWhiteSpace(m))
                    {
                        SelectedModel = m;
                    }
                    if (doc.RootElement.TryGetProperty("RuntimeMode", out var modeProp) && modeProp.GetString() is string rm && !string.IsNullOrWhiteSpace(rm))
                    {
                        SelectedRuntimeMode = DisplayRuntimeModeKey(rm);
                    }
                }
            }
            catch { }
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            BackendStatus = _ipcClient.IsConnected ? "Connected (Local Named Pipe)" : "Disconnected";
            if (!string.IsNullOrEmpty(_ipcClient.ActiveModel))
            {
                SelectedModel = _ipcClient.ActiveModel;
            }
            if (_ipcClient.IsConnected)
            {
                _ = RefreshGovernorStatusAsync();
            }
        }

        private async Task RefreshGovernorStatusAsync()
        {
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
            BackendStatus = "Testing connection...";
            try
            {
                if (!_ipcClient.IsConnected)
                {
                    await _ipcClient.ConnectAsync();
                }
                BackendStatus = _ipcClient.IsConnected
                    ? "Connection verified! Native Rust Backend & AI Orchestrator reachable."
                    : "Failed: Backend Named Pipe not responding.";
            }
            catch (Exception ex)
            {
                BackendStatus = $"Connection test error: {ex.Message}";
            }
        }
    }
}

