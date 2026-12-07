// SON.Desktop/ViewModels/PrivacyPermissionsViewModel.cs — Local vs Cloud Consent, PII Redaction & Data Export ViewModel
using System;
using System.Collections.ObjectModel;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public partial class PrivacyPermissionsViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly IConfirmationService? _confirmationService;

        [ObservableProperty] private string selectedOperatingMode = "local_only";
        [ObservableProperty] private string selectedDefaultAgentMode = "ask";
        [ObservableProperty] private bool memoryEnabled = true;
        [ObservableProperty] private bool allowCloudConversations = false;
        [ObservableProperty] private bool allowCloudFiles = false;
        [ObservableProperty] private bool allowCloudImages = false;
        [ObservableProperty] private bool allowCloudMemory = false;
        [ObservableProperty] private bool redactSensitiveContext = true;
        [ObservableProperty] private bool confirmBeforeCloud = true;
        [ObservableProperty] private bool shareUsageTelemetry = false;
        [ObservableProperty] private string statusMessage = string.Empty;
        [ObservableProperty] private string lastExportPath = string.Empty;

        public ObservableCollection<string> OperatingModes { get; } = new() { "local_only", "hybrid", "cloud_powered" };
        public ObservableCollection<string> AgentModes { get; } = new() { "ask", "research", "task", "computer_use", "automation", "developer" };

        public event EventHandler<ProfileRecordDto>? PrivacyUpdated;

        public PrivacyPermissionsViewModel(IIpcClient ipcClient, IConfirmationService? confirmationService = null)
        {
            _ipcClient = ipcClient;
            _confirmationService = confirmationService;
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = LoadPrivacyStateAsync();
        }

        [RelayCommand]
        public async Task LoadPrivacyStateAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var prof = await _ipcClient.GetActiveProfileAsync();
            if (prof == null) return;
            UiThread.Run(() =>
            {
                SelectedOperatingMode = prof.OperatingMode;
                SelectedDefaultAgentMode = prof.DefaultAgentMode;
                MemoryEnabled = prof.Privacy.MemoryEnabled;
                AllowCloudConversations = prof.Privacy.AllowCloudConversations;
                AllowCloudFiles = prof.Privacy.AllowCloudFiles;
                AllowCloudImages = prof.Privacy.AllowCloudImages;
                AllowCloudMemory = prof.Privacy.AllowCloudMemory;
                RedactSensitiveContext = prof.Privacy.RedactSensitiveContext;
                ConfirmBeforeCloud = prof.Privacy.ConfirmBeforeCloud;
                ShareUsageTelemetry = prof.Privacy.ShareUsageTelemetry;
            });
        }

        [RelayCommand]
        public async Task SavePrivacySettingsAsync()
        {
            var payload = new
            {
                operating_mode = SelectedOperatingMode,
                default_agent_mode = SelectedDefaultAgentMode,
                privacy = new PrivacySettingsDto
                {
                    MemoryEnabled = MemoryEnabled,
                    AllowCloudConversations = AllowCloudConversations,
                    AllowCloudFiles = AllowCloudFiles,
                    AllowCloudImages = AllowCloudImages,
                    AllowCloudMemory = AllowCloudMemory,
                    RedactSensitiveContext = RedactSensitiveContext,
                    ConfirmBeforeCloud = ConfirmBeforeCloud,
                    ShareUsageTelemetry = ShareUsageTelemetry,
                }
            };
            var updated = await _ipcClient.UpdatePrivacyAsync(payload);
            if (updated != null)
            {
                StatusMessage = $"Saved privacy policy (Mode: {updated.OperatingMode}, Cloud Confirm: {updated.Privacy.ConfirmBeforeCloud}).";
                PrivacyUpdated?.Invoke(this, updated);
            }
        }

        [RelayCommand]
        public async Task ExportNonSecretProfileAsync()
        {
            if (_confirmationService != null)
            {
                bool ok = await _confirmationService.ConfirmAsync(
                    "Export Non-Secret Profile Bundle",
                    "Export assistant identity, non-secret provider settings, and approved memory facts? API keys and OAuth tokens are strictly excluded.",
                    "Export JSON");
                if (!ok) return;
            }
            var (okExp, path, msg) = await _ipcClient.ExportProfileAsync(confirmed: true);
            StatusMessage = msg;
            if (okExp && path != null) LastExportPath = path;
        }
    }
}
