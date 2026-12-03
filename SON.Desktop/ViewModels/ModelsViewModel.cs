// SON.Desktop/ViewModels/ModelsViewModel.cs — Local Ollama Catalog, Active Model & RTX 4060 VRAM Residency
using System;
using System.Collections.ObjectModel;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public class ModelCatalogEntry
    {
        public string Name { get; set; } = string.Empty;
        public bool IsActive { get; set; }
        public string RoleHint { get; set; } = "General";
        public string StatusLabel => IsActive ? "Active Model" : "Installed";
    }

    public partial class ModelsViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;

        [ObservableProperty] private string activeModel = "Unavailable";
        [ObservableProperty] private string ollamaHealthText = "Checking...";
        [ObservableProperty] private string vramResidencyText = "Unavailable";
        [ObservableProperty] private string residentCountText = "0";
        [ObservableProperty] private string runtimeMode = "Auto";
        [ObservableProperty] private string statusBanner = "Inspect locally installed Ollama models and switch the active model.";
        [ObservableProperty] private bool isBusy = false;

        public ObservableCollection<ModelCatalogEntry> InstalledModels { get; } = new();
        public ObservableCollection<string> RuntimeModeChoices { get; } = new()
        {
            "Auto",
            "Balanced",
            "Performance",
            "BatterySaver"
        };

        public ModelsViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = RefreshAsync();
        }

        partial void OnRuntimeModeChanged(string value)
        {
            if (!_ipcClient.IsConnected || string.IsNullOrWhiteSpace(value)) return;
            string backendKey = value switch
            {
                "BatterySaver" => "battery_saver",
                "Performance" => "performance",
                "Balanced" => "balanced",
                _ => "auto"
            };
            _ = _ipcClient.SetRuntimeModeAsync(backendKey);
        }

        [RelayCommand]
        public async Task RefreshAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                OllamaHealthText = "Unavailable (Backend offline)";
                VramResidencyText = "Unavailable";
                StatusBanner = "Backend offline — start SON backend to inspect local Ollama models.";
                return;
            }

            IsBusy = true;
            try
            {
                var list = await _ipcClient.ListModelsAsync();
                var health = await _ipcClient.GetSystemHealthAsync();

                RunOnUi(() =>
                {
                    InstalledModels.Clear();
                    if (list != null)
                    {
                        ActiveModel = string.IsNullOrWhiteSpace(list.ActiveModel) ? "Unavailable" : list.ActiveModel;
                        foreach (var name in list.Models)
                        {
                            string role = name.Contains("vl", StringComparison.OrdinalIgnoreCase) || name.Contains("vision", StringComparison.OrdinalIgnoreCase)
                                ? "Vision / VQA"
                                : name.Contains("embed", StringComparison.OrdinalIgnoreCase)
                                    ? "Embeddings"
                                    : name.Contains("coder", StringComparison.OrdinalIgnoreCase)
                                        ? "Coding"
                                        : "Conversation & Planning";
                            InstalledModels.Add(new ModelCatalogEntry
                            {
                                Name = name,
                                IsActive = string.Equals(name, list.ActiveModel, StringComparison.OrdinalIgnoreCase),
                                RoleHint = role
                            });
                        }
                    }

                    if (health != null)
                    {
                        OllamaHealthText = health.HealthSnapshot.Components.TryGetValue("ollama", out var ol)
                            ? $"{ol.State} ({ol.Details})"
                            : "Unknown";
                        var rs = health.ResourceSample;
                        ResidentCountText = rs.ActiveModelResidency.ToString();
                        bool gpuOk = health.HealthSnapshot.Components.TryGetValue("gpu_telemetry", out var gp) && gp.Liveness;
                        VramResidencyText = gpuOk && rs.VramTotalMb > 0
                            ? $"{rs.VramUsedMb} / {rs.VramTotalMb} MB"
                            : "Unavailable";
                    }

                    StatusBanner = InstalledModels.Count > 0
                        ? $"Found {InstalledModels.Count} installed Ollama model(s). Active: {ActiveModel}"
                        : "No local Ollama models returned (ensure Ollama service is running).";
                });
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task ActivateModelAsync(ModelCatalogEntry? entry)
        {
            if (entry == null || !_ipcClient.IsConnected) return;
            IsBusy = true;
            try
            {
                bool ok = await _ipcClient.SetActiveModelAsync(entry.Name);
                StatusBanner = ok
                    ? $"Switched active local model to '{entry.Name}'."
                    : $"Failed to switch model to '{entry.Name}'.";
                if (ok)
                {
                    await RefreshAsync();
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
