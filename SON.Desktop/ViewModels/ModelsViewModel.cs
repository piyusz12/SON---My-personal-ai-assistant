// SON.Desktop/ViewModels/ModelsViewModel.cs — Local Ollama Catalog, Active Model & RTX 4060 VRAM Residency
//
// Architectural role in SON.Desktop:
//   - Displays locally installed Ollama models (`model_list`), GPU/VRAM residency metrics from `system.health`,
//     and allows switching the active model (`model_set`) or Adaptive Resource Governor mode (`runtime.set_mode`).
//   - Uses `_syncingRuntimeMode` guard to avoid echoing backend-hydrated runtime mode changes back over IPC.
using System;
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// Display entry representing a single locally installed Ollama model and its inferred capability role.
    /// </summary>
    public class ModelCatalogEntry
    {
        public string Name { get; set; } = string.Empty;
        public bool IsActive { get; set; }
        public string RoleHint { get; set; } = "General";
        public string StatusLabel => IsActive ? "Active Model" : "Installed";
    }

    /// <summary>
    /// ViewModel for inspecting local Ollama models, VRAM usage, and runtime inference mode selection.
    /// </summary>
    public partial class ModelsViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private bool _syncingRuntimeMode;

        [ObservableProperty] private string activeModel = "Unavailable";
        [ObservableProperty] private string ollamaHealthText = "Checking...";
        [ObservableProperty] private string vramResidencyText = "Unavailable";
        [ObservableProperty] private string residentCountText = "0";
        [ObservableProperty] private string runtimeMode = "Auto";
        [ObservableProperty] private string statusBanner = "Inspect locally installed Ollama models and switch the active model.";
        [ObservableProperty] private bool isBusy = false;

        // SON V4.7 Python Extensions Runtime & Worker State
        [ObservableProperty] private bool pythonRuntimeAvailable = false;
        [ObservableProperty] private string pythonRuntimeBadge = "Unavailable";
        [ObservableProperty] private string pythonVersionText = "Not detected";
        [ObservableProperty] private string pythonRuntimeSourceText = "Base Rust Mode (Optional)";
        [ObservableProperty] private string pythonEnvSummaryText = "Click 'Check Environment' to inspect optional packages offline.";
        [ObservableProperty] private string pythonDiagnosticsText = string.Empty;
        [ObservableProperty] private bool isWorkerDetailOpen = false;
        [ObservableProperty] private string selectedWorkerDetailTitle = string.Empty;
        [ObservableProperty] private string selectedWorkerDetailBody = string.Empty;

        public ObservableCollection<ModelCatalogEntry> InstalledModels { get; } = new();
        public ObservableCollection<PythonWorkerSummaryDto> PythonWorkers { get; } = new();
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

        /// <summary>Loads installed models and GPU residency stats when the Models page becomes active.</summary>
        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = RefreshAsync();
        }

        partial void OnRuntimeModeChanged(string value)
        {
            if (_syncingRuntimeMode || !_ipcClient.IsConnected || string.IsNullOrWhiteSpace(value)) return;
            string backendKey = value switch
            {
                "BatterySaver" => "battery_saver",
                "Performance" => "performance",
                "Balanced" => "balanced",
                _ => "auto"
            };
            _ = _ipcClient.SetRuntimeModeAsync(backendKey);
        }

        /// <summary>Queries <c>model_list</c> and <c>system.health</c> to populate the catalog and VRAM telemetry.</summary>
        [RelayCommand]
        public async Task RefreshAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                OllamaHealthText = "Unavailable (Backend offline)";
                VramResidencyText = "Unavailable";
                PythonRuntimeAvailable = false;
                PythonRuntimeBadge = "Backend Offline";
                PythonRuntimeSourceText = "Connect backend IPC to inspect Python extensions";
                StatusBanner = "Backend offline — start SON backend to inspect local Ollama models.";
                return;
            }

            IsBusy = true;
            try
            {
                var listTask = _ipcClient.ListModelsAsync();
                var healthTask = _ipcClient.GetSystemHealthAsync();
                var pyTask = _ipcClient.GetPythonStatusAsync();
                await Task.WhenAll(listTask, healthTask, pyTask);

                var list = listTask.Result;
                var health = healthTask.Result;
                var pySnap = pyTask.Result;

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
                                    : name.Contains("coder", StringComparison.OrdinalIgnoreCase) || name.Contains("mimo", StringComparison.OrdinalIgnoreCase)
                                        ? "Coding & Agent"
                                        : name.Contains("qwen3:8b", StringComparison.OrdinalIgnoreCase)
                                            ? "Reasoning & Planning"
                                            : "General Conversation";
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
                        _syncingRuntimeMode = true;
                        try
                        {
                            RuntimeMode = health.Limits.ConfiguredMode switch
                            {
                                "battery_saver" => "BatterySaver",
                                "performance" => "Performance",
                                "balanced" => "Balanced",
                                _ => "Auto"
                            };
                        }
                        finally { _syncingRuntimeMode = false; }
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

                    ApplyPythonSnapshot(pySnap);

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

        /// <summary>Sets the chosen Ollama model as active via <c>model_set</c> and refreshes catalog state.</summary>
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

        /// <summary>Starts one isolated Python worker on demand over authenticated Rust IPC.</summary>
        [RelayCommand]
        public async Task StartPythonWorkerAsync(PythonWorkerSummaryDto? worker)
        {
            if (worker == null || !_ipcClient.IsConnected) return;
            IsBusy = true;
            try
            {
                var (ok, _, msg) = await _ipcClient.ControlPythonWorkerAsync(worker.WorkerId, "start");
                PythonDiagnosticsText = msg;
                var snap = await _ipcClient.GetPythonStatusAsync();
                RunOnUi(() => ApplyPythonSnapshot(snap));
                StatusBanner = ok ? msg : $"Start failed: {msg}";
            }
            finally { IsBusy = false; }
        }

        /// <summary>Stops an active Python worker gracefully over authenticated Rust IPC.</summary>
        [RelayCommand]
        public async Task StopPythonWorkerAsync(PythonWorkerSummaryDto? worker)
        {
            if (worker == null || !_ipcClient.IsConnected) return;
            IsBusy = true;
            try
            {
                var (ok, _, msg) = await _ipcClient.ControlPythonWorkerAsync(worker.WorkerId, "stop");
                PythonDiagnosticsText = msg;
                var snap = await _ipcClient.GetPythonStatusAsync();
                RunOnUi(() => ApplyPythonSnapshot(snap));
                StatusBanner = ok ? msg : $"Stop failed: {msg}";
            }
            finally { IsBusy = false; }
        }

        /// <summary>Toggles whether a Python worker is enabled in Rust `DefensiveToolRegistry`.</summary>
        [RelayCommand]
        public async Task TogglePythonWorkerEnabledAsync(PythonWorkerSummaryDto? worker)
        {
            if (worker == null || !_ipcClient.IsConnected) return;
            IsBusy = true;
            try
            {
                string action = worker.Enabled ? "disable" : "enable";
                var (ok, _, msg) = await _ipcClient.ControlPythonWorkerAsync(worker.WorkerId, action);
                PythonDiagnosticsText = msg;
                var snap = await _ipcClient.GetPythonStatusAsync();
                RunOnUi(() => ApplyPythonSnapshot(snap));
                StatusBanner = ok ? msg : $"Toggle failed: {msg}";
            }
            finally { IsBusy = false; }
        }

        /// <summary>Inspects worker manifest permissions, resource budgets, and installed package versions.</summary>
        [RelayCommand]
        public async Task InspectPythonWorkerAsync(PythonWorkerSummaryDto? worker)
        {
            if (worker == null || !_ipcClient.IsConnected) return;
            IsBusy = true;
            try
            {
                var inspect = await _ipcClient.InspectPythonWorkerAsync(worker.WorkerId);
                RunOnUi(() =>
                {
                    if (inspect?.Worker == null)
                    {
                        PythonDiagnosticsText = $"Failed inspecting worker '{worker.WorkerId}'.";
                        return;
                    }
                    var w = inspect.Worker;
                    string pkgLines = inspect.Environment?.Packages != null && inspect.Environment.Packages.Count > 0
                        ? string.Join(", ", inspect.Environment.Packages.Select(kv => $"{kv.Key}: {kv.Value ?? "missing"}"))
                        : w.DependencySummary;
                    SelectedWorkerDetailTitle = $"{w.DisplayName} ({w.WorkerId} v{w.Version})";
                    SelectedWorkerDetailBody =
                        $"State: {w.StateBadge} | Python: {w.PythonVersion ?? PythonVersionText}\n" +
                        $"Resources: {w.ResourceSummary}\n" +
                        $"Execution: {w.ExecutionSummary}\n" +
                        $"Network Allowed: {w.AllowNetwork} | Subprocess Allowed: {w.AllowSubprocess}\n" +
                        $"Operations: {string.Join(", ", w.Operations)}\n" +
                        $"Dependencies: {pkgLines}" +
                        (string.IsNullOrWhiteSpace(w.LastError) ? "" : $"\nLast Error: {w.LastError}");
                    IsWorkerDetailOpen = true;
                });
            }
            finally { IsBusy = false; }
        }

        [RelayCommand]
        public void CloseWorkerDetail()
        {
            IsWorkerDetailOpen = false;
        }

        /// <summary>Refreshes Python runtime discovery and inspects optional dependency versions offline.</summary>
        [RelayCommand]
        public async Task CheckPythonEnvironmentAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                PythonEnvSummaryText = "Backend IPC disconnected — cannot inspect Python environment.";
                return;
            }
            IsBusy = true;
            try
            {
                var snap = await _ipcClient.RefreshPythonRuntimeAsync();
                var env = await _ipcClient.CheckPythonEnvironmentAsync();
                RunOnUi(() =>
                {
                    ApplyPythonSnapshot(snap);
                    if (env != null && env.Packages.Count > 0)
                    {
                        string installed = string.Join(", ",
                            env.Packages.Where(p => !string.IsNullOrEmpty(p.Value)).Select(p => $"{p.Key} {p.Value}"));
                        string missing = env.MissingPackages.Count > 0
                            ? $" | Missing optional: {string.Join(", ", env.MissingPackages)}"
                            : "";
                        PythonEnvSummaryText = string.IsNullOrEmpty(installed)
                            ? $"Python {env.PythonVersion ?? "unavailable"} — zero optional packages installed{missing}"
                            : $"Installed: {installed}{missing}";
                    }
                    else
                    {
                        PythonEnvSummaryText = snap?.Runtime.Reason ?? "Python runtime not configured.";
                    }
                });
            }
            finally { IsBusy = false; }
        }

        /// <summary>Opens the local V4.7 Worker SDK documentation queried cleanly from backend IPC.</summary>
        [RelayCommand]
        public async Task OpenPythonDocsAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var (sdkPath, readmePath) = await _ipcClient.GetPythonDocsAsync();
            string? target = File.Exists(sdkPath) ? sdkPath : (File.Exists(readmePath) ? readmePath : null);
            string? ext = target != null ? Path.GetExtension(target) : null;
            bool isAllowedDoc = ext != null && (ext.Equals(".md", StringComparison.OrdinalIgnoreCase)
                || ext.Equals(".txt", StringComparison.OrdinalIgnoreCase)
                || ext.Equals(".html", StringComparison.OrdinalIgnoreCase));
            if (!string.IsNullOrEmpty(target) && isAllowedDoc)
            {
                try
                {
                    Process.Start(new ProcessStartInfo(Path.GetFullPath(target)) { UseShellExecute = true });
                    PythonDiagnosticsText = $"Opened documentation: {target}";
                }
                catch (Exception ex)
                {
                    PythonDiagnosticsText = $"Docs path: {target} ({ex.Message})";
                }
            }
            else
            {
                PythonDiagnosticsText = $"Documentation paths: {sdkPath ?? readmePath ?? "docs/SON_V4_7_WORKER_SDK.md"}";
            }
        }

        private void ApplyPythonSnapshot(PythonRuntimeSnapshotDto? pySnap)
        {
            PythonWorkers.Clear();
            if (pySnap == null)
            {
                PythonRuntimeAvailable = false;
                PythonRuntimeBadge = "Unavailable";
                PythonVersionText = "Not available";
                PythonRuntimeSourceText = "No Python snapshot returned";
                return;
            }

            PythonRuntimeAvailable = pySnap.Runtime.Available;
            PythonRuntimeBadge = pySnap.Runtime.Available
                ? $"Ready ({pySnap.ActiveWorkers}/{pySnap.MaxConcurrentWorkers} active)"
                : "Optional (Not Configured)";
            PythonVersionText = string.IsNullOrWhiteSpace(pySnap.Runtime.VersionString)
                ? "Unavailable"
                : $"Python {pySnap.Runtime.VersionString}";
            PythonRuntimeSourceText = pySnap.Runtime.Available
                ? $"Source: {pySnap.Runtime.Source} {(pySnap.Runtime.UvAvailable ? $"| {pySnap.Runtime.UvVersion}" : "")}"
                : pySnap.Runtime.Reason;

            if (pySnap.ManifestErrors.Count > 0)
            {
                PythonDiagnosticsText = $"Manifest errors ({pySnap.ManifestErrors.Count}): {string.Join(" ; ", pySnap.ManifestErrors)}";
            }

            foreach (var w in pySnap.Workers)
            {
                PythonWorkers.Add(w);
            }
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
