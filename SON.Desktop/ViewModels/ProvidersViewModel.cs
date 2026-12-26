// SON.Desktop/ViewModels/ProvidersViewModel.cs — Multi-Provider BYOK DPAPI, Routing & Cost Governance ViewModel
using System;
using System.Collections.ObjectModel;
using System.Linq;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public partial class ProvidersViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly INavigationService? _navigationService;

        [ObservableProperty] private string activeProviderId = "ollama_local";
        [ObservableProperty] private string selectedExecutionMode = "local_only";
        [ObservableProperty] private string executionModeDescription = "Use local AI providers for inference. External connectors remain independently controlled.";
        [ObservableProperty] private int activeConnectorCount = 0;
        [ObservableProperty] private string pricingCatalogUpdatedAt = string.Empty;
        [ObservableProperty] private ProviderConfigDto? selectedProvider;

        // Provider editor / add form (secrets transmitted once into Rust DPAPI, never stored in JSON)
        [ObservableProperty] private string editProviderId = "openai_cloud";
        [ObservableProperty] private string editKind = "openai";
        [ObservableProperty] private string editDisplayName = "OpenAI";
        [ObservableProperty] private string editBaseUrl = "https://api.openai.com/v1";
        [ObservableProperty] private string editDefaultModel = "gpt-4o-mini";
        [ObservableProperty] private string editApiKey = string.Empty;
        [ObservableProperty] private string? editFallbackProviderId;
        [ObservableProperty] private bool editAllowExplicitFallback = false;
        [ObservableProperty] private string editDailyBudgetUsd = string.Empty;
        [ObservableProperty] private string statusMessage = string.Empty;
        [ObservableProperty] private string testReportMessage = string.Empty;

        // Task Role Routing editor
        [ObservableProperty] private string selectedTaskRole = "coding";
        [ObservableProperty] private string routeProviderId = "ollama_local";
        [ObservableProperty] private string routeModelOverride = string.Empty;

        public event EventHandler<ProfileRecordDto>? ExecutionModeChanged;

        public ObservableCollection<ProviderConfigDto> Providers { get; } = new();
        public ObservableCollection<ProviderUsageStatsDto> UsageStats { get; } = new();
        public ObservableCollection<string> ProviderKinds { get; } = new()
        {
            "ollama", "openai_compatible_local", "openai", "anthropic", "gemini", "generic_openai_compatible"
        };
        public ObservableCollection<string> TaskRoles { get; } = new()
        {
            "default_chat", "coding", "planning", "vision", "embedding", "summarization", "fast_response"
        };

        public ProvidersViewModel(IIpcClient ipcClient, INavigationService? navigationService = null)
        {
            _ipcClient = ipcClient;
            _navigationService = navigationService;
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = RefreshAllAsync();
        }

        partial void OnSelectedProviderChanged(ProviderConfigDto? value)
        {
            if (value == null) return;
            EditProviderId = value.ProviderId;
            EditKind = value.Kind;
            EditDisplayName = value.DisplayName;
            EditBaseUrl = value.BaseUrl ?? string.Empty;
            EditDefaultModel = value.DefaultModel;
            EditFallbackProviderId = value.FallbackProviderId;
            EditAllowExplicitFallback = value.AllowExplicitFallback;
            EditDailyBudgetUsd = value.DailyBudgetUsd.HasValue ? value.DailyBudgetUsd.Value.ToString("0.00") : string.Empty;
            EditApiKey = string.Empty;
        }

        [RelayCommand]
        public async Task RefreshAllAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var list = await _ipcClient.ListProvidersAsync();
            var usage = await _ipcClient.GetUsageSnapshotAsync();
            var profile = await _ipcClient.GetActiveProfileAsync();
            var conns = await _ipcClient.ListConnectorsAsync();
            UiThread.Run(() =>
            {
                if (list != null)
                {
                    Providers.Clear();
                    foreach (var p in list.Providers) Providers.Add(p);
                    ActiveProviderId = list.ActiveProviderId;
                    PricingCatalogUpdatedAt = list.PricingCatalogUpdatedAt;
                    SelectedProvider ??= Providers.FirstOrDefault(p => p.ProviderId == ActiveProviderId) ?? Providers.FirstOrDefault();
                }
                if (profile != null)
                {
                    ApplyExecutionModeLabels(profile.OperatingMode);
                }
                ActiveConnectorCount = conns.Count(c => c.Connected);
                UsageStats.Clear();
                foreach (var u in usage) UsageStats.Add(u);
            });
        }

        private void ApplyExecutionModeLabels(string? rawMode)
        {
            SelectedExecutionMode = string.IsNullOrWhiteSpace(rawMode) ? "local_only" : rawMode;
            ExecutionModeDescription = SelectedExecutionMode switch
            {
                "hybrid" => "Use local AI when possible and approved cloud providers when configured.",
                "cloud_powered" => "Use configured cloud AI providers.",
                _ => "Use local AI providers for inference. External connectors maintain their own permissions."
            };
        }

        [RelayCommand]
        public async Task SelectExecutionModeAsync(string? mode)
        {
            if (string.IsNullOrWhiteSpace(mode)) return;
            var active = await _ipcClient.GetActiveProfileAsync();
            var updated = await _ipcClient.UpdatePrivacyAsync(new
            {
                profile_id = active?.ProfileId,
                operating_mode = mode,
            });
            ApplyExecutionModeLabels(mode);
            StatusMessage = $"AI inference execution mode updated to '{mode}'.";
            if (updated != null)
            {
                ExecutionModeChanged?.Invoke(this, updated);
            }
        }

        [RelayCommand]
        public void OpenLocalModelsCatalog() => _navigationService?.NavigateTo(NavigationPage.Models);

        [RelayCommand]
        public async Task SaveProviderAsync()
        {
            if (string.IsNullOrWhiteSpace(EditProviderId)) return;
            double? dailyUsd = double.TryParse(EditDailyBudgetUsd, out var parsed) && parsed > 0 ? parsed : null;
            var cfg = new ProviderConfigDto
            {
                ProviderId = EditProviderId.Trim(),
                Kind = EditKind,
                DisplayName = string.IsNullOrWhiteSpace(EditDisplayName) ? EditProviderId.Trim() : EditDisplayName.Trim(),
                BaseUrl = string.IsNullOrWhiteSpace(EditBaseUrl) ? null : EditBaseUrl.Trim(),
                Enabled = true,
                IsPrimary = SelectedProvider?.ProviderId == EditProviderId && (SelectedProvider?.IsPrimary ?? false),
                DefaultModel = EditDefaultModel.Trim(),
                FallbackProviderId = string.IsNullOrWhiteSpace(EditFallbackProviderId) ? null : EditFallbackProviderId.Trim(),
                AllowExplicitFallback = EditAllowExplicitFallback,
                DailyBudgetUsd = dailyUsd,
            };

            string? secret = string.IsNullOrWhiteSpace(EditApiKey) ? null : EditApiKey.Trim();
            var saved = await _ipcClient.UpsertProviderAsync(cfg, secret);
            EditApiKey = string.Empty;
            if (saved != null)
            {
                StatusMessage = $"Saved provider '{saved.DisplayName}' (API key stored in Windows DPAPI vault: {saved.KeyBadge}).";
                await RefreshAllAsync();
            }
            else
            {
                StatusMessage = "Failed to save provider configuration.";
            }
        }

        [RelayCommand]
        public async Task SetActiveProviderAsync(ProviderConfigDto? target)
        {
            var p = target ?? SelectedProvider;
            if (p == null) return;
            if (await _ipcClient.SetActiveProviderAsync(p.ProviderId))
            {
                StatusMessage = $"Active primary provider switched to '{p.DisplayName}'.";
                await RefreshAllAsync();
            }
        }

        [RelayCommand]
        public async Task TestSelectedProviderAsync()
        {
            string pid = SelectedProvider?.ProviderId ?? EditProviderId;
            if (string.IsNullOrWhiteSpace(pid)) return;
            TestReportMessage = $"Testing connection for '{pid}'...";
            var rep = await _ipcClient.TestProviderAsync(pid);
            TestReportMessage = rep != null
                ? $"{(rep.Healthy ? "ONLINE" : "UNHEALTHY")} · Models: {rep.ModelsDiscovered} · Latency: {rep.LatencyMs:F0} ms · {rep.Message}"
                : "Health test unavailable.";
        }

        [RelayCommand]
        public async Task ClearSelectedKeyAsync()
        {
            string pid = SelectedProvider?.ProviderId ?? EditProviderId;
            if (string.IsNullOrWhiteSpace(pid)) return;
            if (await _ipcClient.ClearProviderKeyAsync(pid))
            {
                StatusMessage = $"Cleared DPAPI API key for '{pid}'.";
                await RefreshAllAsync();
            }
        }

        [RelayCommand]
        public async Task SaveTaskRouteAsync()
        {
            if (await _ipcClient.SetTaskRouteAsync(SelectedTaskRole, RouteProviderId, string.IsNullOrWhiteSpace(RouteModelOverride) ? null : RouteModelOverride.Trim()))
            {
                StatusMessage = $"Routed task role '{SelectedTaskRole}' -> '{RouteProviderId}'.";
                await RefreshAllAsync();
            }
        }
    }
}
