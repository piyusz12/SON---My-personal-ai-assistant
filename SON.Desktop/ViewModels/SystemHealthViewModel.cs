// SON.Desktop/ViewModels/SystemHealthViewModel.cs — SON V4.5 Self-Healing Health & Diagnostics ViewModel
//
// Architectural role in SON.Desktop:
//   - Displays the 19-component backend health matrix, circuit breaker states, supervised background tasks,
//     structured diagnostic ring buffer (`system.diagnostics`), safe subsystem recovery actions,
//     and two-step redacted support-bundle preview/export (`diagnostics.preview_bundle` / `export_bundle`).
using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Microsoft.Win32;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// ViewModel for inspecting subsystem health, circuit breakers, structured diagnostics,
    /// safe recovery triggers, and sanitized support-bundle exports.
    /// </summary>
    public partial class SystemHealthViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly IBackendProcessManager _backendProcessManager;

        [ObservableProperty] private string overallStatus = "Checking...";
        [ObservableProperty] private string backendStatus = "Unknown";
        [ObservableProperty] private string desktopStatus = "Online (WPF .NET 8)";
        [ObservableProperty] private string ipcStatus = "Disconnected";
        [ObservableProperty] private string resourcePressureText = "Unknown";
        [ObservableProperty] private string runtimeModeText = "auto";
        [ObservableProperty] private string storageStatusText = "Unknown";
        [ObservableProperty] private string modelStatusText = "Unknown";

        [ObservableProperty] private string cpuUsageText = "Unavailable";
        [ObservableProperty] private string processMemoryText = "Unavailable";
        [ObservableProperty] private string systemMemoryText = "Unavailable";
        [ObservableProperty] private string gpuVramText = "Unavailable";
        [ObservableProperty] private string activeModelsText = "0";
        [ObservableProperty] private string activeWorkflowsText = "0";
        [ObservableProperty] private string activeBrowsersText = "0";
        [ObservableProperty] private string supervisedTasksText = "0";
        [ObservableProperty] private string ipcConnectionsText = "0";

        [ObservableProperty] private string selectedRecoveryTarget = "windows_uia_worker";
        [ObservableProperty] private bool confirmSensitiveRecovery = false;
        [ObservableProperty] private string selectedDiagnosticCategory = "all";
        [ObservableProperty] private string diagnosticSummaryText = "0 errors | 0 slow ops | 0 recoveries";
        [ObservableProperty] private string statusBanner = "Ready to inspect SON health & diagnostics.";

        [ObservableProperty] private bool isBundlePreviewOpen = false;
        [ObservableProperty] private string bundlePreviewSummary = string.Empty;
        [ObservableProperty] private bool confirmBundleExport = false;

        public ObservableCollection<string> RecoveryTargets { get; } = new()
        {
            "windows_uia_worker",
            "audio_devices",
            "ollama",
            "mcp",
            "browser_sessions",
            "sqlite_backup",
            "idle_maintenance",
        };

        public ObservableCollection<string> DiagnosticCategories { get; } = new()
        {
            "all",
            "error",
            "slow_operation",
            "recovery",
            "circuit_breaker",
            "lifecycle",
        };

        public ObservableCollection<ComponentHealthDto> Components { get; } = new();
        public ObservableCollection<CircuitBreakerDto> CircuitBreakers { get; } = new();
        public ObservableCollection<SupervisedTaskDto> SupervisedTasks { get; } = new();
        public ObservableCollection<DiagnosticRecordDto> DiagnosticRecords { get; } = new();
        public ObservableCollection<BundleFileChecksumDto> BundlePreviewFiles { get; } = new();

        public SystemHealthViewModel(IIpcClient ipcClient, IBackendProcessManager backendProcessManager)
        {
            _ipcClient = ipcClient;
            _backendProcessManager = backendProcessManager;
        }

        /// <summary>Refreshes full system health and filtered diagnostic logs on page activation.</summary>
        public override void OnNavigatedTo()
        {
            _ = RefreshHealthAsync();
        }

        partial void OnSelectedDiagnosticCategoryChanged(string value)
        {
            _ = RefreshDiagnosticsOnlyAsync();
        }

        /// <summary>Fetches <c>system.health</c> and diagnostics, or degrades cleanly if IPC is offline.</summary>
        [RelayCommand]
        public async Task RefreshHealthAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                BackendStatus = _backendProcessManager.IsBackendRunning ? "Running (IPC Offline)" : "Offline";
                IpcStatus = "Disconnected";
                OverallStatus = "Degraded";
                CpuUsageText = "Unavailable";
                ProcessMemoryText = "Unavailable";
                SystemMemoryText = "Unavailable";
                GpuVramText = "Unavailable";
                StatusBanner = "Backend IPC disconnected — click Reconnect Backend to restore telemetry.";
                return;
            }

            var health = await _ipcClient.GetSystemHealthAsync();
            if (health != null)
            {
                ApplySystemHealth(health);
            }

            await RefreshDiagnosticsOnlyAsync();
        }

        private void ApplySystemHealth(SystemHealthResponseDto h)
        {
            OverallStatus = h.OverallStatus.ToUpperInvariant();
            IpcStatus = _ipcClient.IsConnected ? $"Connected ({h.IpcConnections} active)" : "Disconnected";
            ResourcePressureText = h.Limits.PressureState.ToUpperInvariant();
            RuntimeModeText = $"{h.Limits.EffectiveMode} (cfg: {h.Limits.ConfiguredMode})";

            var comps = h.HealthSnapshot.Components;
            BackendStatus = comps.TryGetValue("rust_backend", out var rb) ? $"{rb.State} ({rb.Details})" : "Healthy";
            StorageStatusText = comps.TryGetValue("sqlite_structured", out var sq) ? $"{sq.State} ({sq.Details})" : "Unknown";
            ModelStatusText = comps.TryGetValue("ollama", out var ol)
                ? (ol.Capabilities.Count > 0 ? $"{ol.State} ({ol.Capabilities.Count} ready)" : $"{ol.State} ({ol.Details})")
                : "Unknown";

            var rs = h.ResourceSample;
            CpuUsageText = $"{rs.CpuPercent:F1}%";
            ProcessMemoryText = rs.ProcessRssBytes > 0 ? $"{rs.ProcessRssBytes / (1024.0 * 1024.0):F1} MB RSS" : "Unavailable";
            SystemMemoryText = rs.RamTotalBytes > 0
                ? $"{rs.RamUsedBytes / (1024.0 * 1024.0 * 1024.0):F1} / {rs.RamTotalBytes / (1024.0 * 1024.0 * 1024.0):F1} GB"
                : "Unavailable";
            bool gpuReady = comps.TryGetValue("gpu_telemetry", out var gp) && gp.Liveness;
            GpuVramText = gpuReady && rs.VramTotalMb > 0
                ? $"{rs.VramUsedMb} / {rs.VramTotalMb} MB"
                : "Unavailable";

            ActiveModelsText = rs.ActiveModelResidency.ToString();
            ActiveWorkflowsText = h.ActiveWorkflows.ToString();
            ActiveBrowsersText = h.ActiveBrowserSessions.ToString();
            SupervisedTasksText = h.SupervisedTasks.Count.ToString();
            IpcConnectionsText = h.IpcConnections.ToString();

            Components.Clear();
            foreach (var kv in comps.OrderBy(k => k.Key, StringComparer.Ordinal))
            {
                Components.Add(kv.Value);
            }

            CircuitBreakers.Clear();
            foreach (var cb in h.CircuitBreakers) CircuitBreakers.Add(cb);

            SupervisedTasks.Clear();
            foreach (var t in h.SupervisedTasks) SupervisedTasks.Add(t);
        }

        private async Task RefreshDiagnosticsOnlyAsync()
        {
            if (!_ipcClient.IsConnected) return;
            try
            {
                string? catFilter = string.Equals(SelectedDiagnosticCategory, "all", StringComparison.OrdinalIgnoreCase)
                    ? null
                    : SelectedDiagnosticCategory;
                var diag = await _ipcClient.GetSystemDiagnosticsAsync(120, catFilter);
                if (diag != null)
                {
                    UiThread.Run(() =>
                    {
                        DiagnosticSummaryText = $"{diag.ErrorsTotal} errors | {diag.SlowOperationsTotal} slow ops | {diag.RecoveryEventsTotal} recoveries | sink={(diag.SinkHealthy ? "OK" : "Degraded")}";
                        DiagnosticRecords.Clear();
                        foreach (var rec in diag.Records)
                        {
                            DiagnosticRecords.Add(rec);
                        }
                    });
                }
            }
            catch { }
        }

        /// <summary>
        /// Triggers <c>system.recovery_action</c> for the selected subsystem, requiring explicit checkbox
        /// confirmation for state-sensitive targets (<c>sqlite_backup</c>, <c>browser_sessions</c>, <c>mcp</c>).
        /// </summary>
        [RelayCommand]
        public async Task RestartSafeSubsystemAsync()
        {
            if (string.IsNullOrWhiteSpace(SelectedRecoveryTarget)) return;
            bool needsConfirm = SelectedRecoveryTarget is "sqlite_backup" or "browser_sessions" or "mcp";
            if (needsConfirm && !ConfirmSensitiveRecovery)
            {
                StatusBanner = $"Tick 'Confirm state-sensitive recovery' before running '{SelectedRecoveryTarget}'.";
                return;
            }
            var (ok, msg) = await _ipcClient.RecoverSubsystemAsync(SelectedRecoveryTarget, ConfirmSensitiveRecovery || !needsConfirm);
            ConfirmSensitiveRecovery = false;
            StatusBanner = msg;
            if (ok) await RefreshHealthAsync();
        }

        [RelayCommand]
        public async Task ReconnectBackendAsync()
        {
            StatusBanner = "Reconnecting Named Pipe IPC & verifying backend...";
            bool ok = await _backendProcessManager.EnsureBackendRunningAsync();
            StatusBanner = ok ? "Backend reconnected cleanly." : (_backendProcessManager.LastError ?? "Reconnect failed.");
            await RefreshHealthAsync();
        }

        [RelayCommand]
        public async Task PauseAutomationAsync()
        {
            var st = await _ipcClient.GlobalAutomationControlAsync("automation.pause_all");
            StatusBanner = st != null ? "Background automation paused." : "Failed to pause automation.";
            await RefreshHealthAsync();
        }

        [RelayCommand]
        public async Task ResumeAutomationAsync()
        {
            var st = await _ipcClient.GlobalAutomationControlAsync("automation.resume_all");
            StatusBanner = st != null ? "Background automation resumed." : "Failed to resume automation.";
            await RefreshHealthAsync();
        }

        [RelayCommand]
        public async Task ClearDiagnosticFiltersAsync()
        {
            SelectedDiagnosticCategory = "all";
            await RefreshDiagnosticsOnlyAsync();
            StatusBanner = "Diagnostic filters cleared.";
        }

        [RelayCommand]
        public async Task ClearDiagnosticBufferAsync()
        {
            if (await _ipcClient.ClearDiagnosticsAsync())
            {
                DiagnosticRecords.Clear();
                StatusBanner = "In-memory diagnostic ring buffer cleared (security audit preserved).";
            }
        }

        [RelayCommand]
        public void OpenLogFolder()
        {
            try
            {
                SonPaths.EnsureLayout();
                Directory.CreateDirectory(SonPaths.LogsDirectory);
                Process.Start(new ProcessStartInfo
                {
                    FileName = SonPaths.LogsDirectory,
                    UseShellExecute = true,
                });
            }
            catch (Exception ex)
            {
                StatusBanner = $"Unable to open log folder: {ex.Message}";
            }
        }

        /// <summary>Fetches a redacted manifest preview before allowing support-bundle ZIP export.</summary>
        [RelayCommand]
        public async Task PreviewSupportBundleAsync()
        {
            try
            {
                var prev = await _ipcClient.PreviewSupportBundleAsync();
                if (prev == null)
                {
                    UiThread.Run(() => StatusBanner = "Unable to preview support bundle (backend unavailable).");
                    return;
                }
                UiThread.Run(() =>
                {
                    BundlePreviewFiles.Clear();
                    foreach (var f in prev.Entries) BundlePreviewFiles.Add(f);
                    BundlePreviewSummary = $"{prev.WarningNote}\nExcluded: {string.Join(", ", prev.ExcludedSensitiveCategories)} ({prev.Entries.Count} files, {prev.TotalUncompressedBytes / 1024.0:F1} KB).";
                    ConfirmBundleExport = false;
                    IsBundlePreviewOpen = true;
                });
            }
            catch (Exception ex)
            {
                UiThread.Run(() => StatusBanner = $"Support bundle preview failed: {ex.Message}");
            }
        }

        [RelayCommand]
        public void CloseBundlePreview()
        {
            IsBundlePreviewOpen = false;
            ConfirmBundleExport = false;
        }

        /// <summary>Exports a SHA-256 verified, redacted diagnostic ZIP after explicit user review confirmation.</summary>
        [RelayCommand]
        public async Task ExportSupportBundleAsync()
        {
            if (!ConfirmBundleExport)
            {
                StatusBanner = "Please inspect the bundle contents and confirm before exporting.";
                return;
            }
            var dlg = new SaveFileDialog
            {
                Title = "Save Sanitized SON Support Bundle",
                Filter = "ZIP Archive (*.zip)|*.zip",
                FileName = $"SON_Support_Bundle_{DateTime.Now:yyyyMMdd_HHmmss}.zip",
                InitialDirectory = SonPaths.DataRoot,
            };
            if (dlg.ShowDialog() != true) return;
            var res = await _ipcClient.ExportSupportBundleAsync(dlg.FileName, true);
            StatusBanner = res.Success ? $"Support bundle exported to {res.Path} (SHA-256: {res.Sha256})" : res.Message;
            IsBundlePreviewOpen = false;
            ConfirmBundleExport = false;
        }
    }
}
