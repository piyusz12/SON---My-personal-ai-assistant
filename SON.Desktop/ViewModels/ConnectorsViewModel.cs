// SON.Desktop/ViewModels/ConnectorsViewModel.cs — External Service Connectors & OAuth PKCE ViewModel
using System;
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.Linq;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public partial class ConnectorsViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;

        [ObservableProperty] private ConnectorSummaryDto? selectedConnector;
        [ObservableProperty] private string clientIdInput = string.Empty;
        [ObservableProperty] private string personalTokenInput = string.Empty;
        [ObservableProperty] private string accountLabelInput = string.Empty;
        [ObservableProperty] private string oauthCodeInput = string.Empty;
        [ObservableProperty] private string pendingOauthState = string.Empty;
        [ObservableProperty] private string authorizeUrl = string.Empty;
        [ObservableProperty] private string redirectUriInfo = string.Empty;
        [ObservableProperty] private bool isAwaitingOAuthCallback = false;
        [ObservableProperty] private bool readOnlyMode = true;
        [ObservableProperty] private string selectedPermissionTier = "read_only";
        [ObservableProperty] private string allowedOperationsCsv = string.Empty;
        [ObservableProperty] private string statusMessage = string.Empty;
        private System.Threading.CancellationTokenSource? _oauthCts;

        public ObservableCollection<string> PermissionTierOptions { get; } = new()
        {
            "read_only",
            "ask_every_time",
            "allow_specific_actions",
        };

        public ObservableCollection<ConnectorSummaryDto> Connectors { get; } = new();

        public ConnectorsViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = RefreshConnectorsAsync();
        }

        partial void OnSelectedConnectorChanged(ConnectorSummaryDto? value)
        {
            if (value == null) return;
            ClientIdInput = value.ClientId;
            ReadOnlyMode = value.ReadOnly;
            SelectedPermissionTier = string.IsNullOrWhiteSpace(value.PermissionTier)
                ? (value.ReadOnly ? "read_only" : "ask_every_time")
                : value.PermissionTier;
            AllowedOperationsCsv = value.AllowedOperations != null ? string.Join(", ", value.AllowedOperations) : string.Empty;
            AccountLabelInput = value.AccountLabel ?? string.Empty;
            PersonalTokenInput = string.Empty;
        }

        partial void OnReadOnlyModeChanged(bool value)
        {
            if (value) SelectedPermissionTier = "read_only";
            else if (SelectedPermissionTier == "read_only") SelectedPermissionTier = "ask_every_time";
        }

        [RelayCommand]
        public async Task RefreshConnectorsAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var list = await _ipcClient.ListConnectorsAsync();
            UiThread.Run(() =>
            {
                Connectors.Clear();
                foreach (var c in list) Connectors.Add(c);
                SelectedConnector ??= Connectors.FirstOrDefault();
            });
        }

        [RelayCommand]
        public async Task SaveConnectorPermissionsAsync()
        {
            if (SelectedConnector == null) return;
            string tier = ReadOnlyMode ? "read_only" : SelectedPermissionTier;
            var allowedOps = AllowedOperationsCsv
                .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
                .ToList();
            string trimmedClientId = ClientIdInput.Trim();
            bool clientIdChanged = !string.Equals(SelectedConnector.ClientId, trimmedClientId, StringComparison.Ordinal);
            SelectedConnector.ClientId = trimmedClientId;
            SelectedConnector.ReadOnly = tier == "read_only";
            SelectedConnector.PermissionTier = tier;
            SelectedConnector.AllowedOperations = allowedOps;

            ConnectorSummaryDto? updated = clientIdChanged
                ? await _ipcClient.ConfigureConnectorAsync(SelectedConnector)
                : null;
            var scoped = await _ipcClient.SetConnectorPermissionPolicyAsync(SelectedConnector.ConnectorId, tier, allowedOps);
            var effective = scoped ?? updated;
            if (effective != null)
            {
                StatusMessage = $"Updated '{effective.DisplayName}' trust tier ({tier}).";
                await RefreshConnectorsAsync();
            }
        }

        [RelayCommand]
        public async Task SavePersonalTokenAsync()
        {
            if (SelectedConnector == null || string.IsNullOrWhiteSpace(PersonalTokenInput)) return;
            var res = await _ipcClient.SetConnectorTokenAsync(
                SelectedConnector.ConnectorId,
                PersonalTokenInput.Trim(),
                string.IsNullOrWhiteSpace(AccountLabelInput) ? null : AccountLabelInput.Trim());
            PersonalTokenInput = string.Empty;
            if (res != null)
            {
                StatusMessage = $"Stored encrypted DPAPI token for '{res.DisplayName}'.";
                await RefreshConnectorsAsync();
            }
        }

        [RelayCommand]
        public async Task StartOAuthPkceAsync()
        {
            if (SelectedConnector == null) return;
            _oauthCts?.Cancel();
            _oauthCts?.Dispose();
            _oauthCts = new System.Threading.CancellationTokenSource(TimeSpan.FromSeconds(190));

            IsAwaitingOAuthCallback = true;
            var pkce = await _ipcClient.BeginConnectorLoopbackOAuthAsync(
                SelectedConnector.ConnectorId,
                ClientIdInput.Trim(),
                180,
                _oauthCts.Token);
            if (pkce == null)
            {
                IsAwaitingOAuthCallback = false;
                StatusMessage = "Could not start desktop loopback OAuth listener (verify OAuth Client ID is entered).";
                return;
            }

            PendingOauthState = pkce.State;
            AuthorizeUrl = pkce.AuthorizeUrl;
            RedirectUriInfo = pkce.RedirectUri;
            if (!IsSafeAuthorizeUri(pkce.AuthorizeUrl))
            {
                IsAwaitingOAuthCallback = false;
                StatusMessage = "Blocked unsafe OAuth authorization URL (only HTTPS or local loopback HTTP is permitted).";
                return;
            }
            StatusMessage = $"Listening on {pkce.RedirectUri}. Opening browser for consent...";
            try { Process.Start(new ProcessStartInfo(pkce.AuthorizeUrl) { UseShellExecute = true }); } catch { }

            if (!string.IsNullOrEmpty(pkce.SessionId))
            {
                try
                {
                    while (!_oauthCts.Token.IsCancellationRequested)
                    {
                        await Task.Delay(500, _oauthCts.Token);
                        var (loopback, _) = await _ipcClient.GetConnectorOAuthStatusAsync(
                            SelectedConnector.ConnectorId,
                            pkce.SessionId,
                            _oauthCts.Token);
                        if (loopback == null) continue;
                        if (loopback.Status == "completed")
                        {
                            StatusMessage = $"OAuth connected securely for '{SelectedConnector.DisplayName}' in Windows DPAPI vault.";
                            await RefreshConnectorsAsync();
                            break;
                        }
                        if (loopback.Status == "failed" || loopback.Status == "expired")
                        {
                            StatusMessage = $"OAuth {loopback.Status}: {loopback.Error ?? "Consent cancelled or timed out."}";
                            break;
                        }
                    }
                }
                catch (OperationCanceledException)
                {
                    StatusMessage = "Browser OAuth wait cancelled.";
                }
                finally
                {
                    IsAwaitingOAuthCallback = false;
                }
            }
            else
            {
                IsAwaitingOAuthCallback = false;
            }
        }

        [RelayCommand]
        public void CancelOAuthWait()
        {
            try { _oauthCts?.Cancel(); } catch { }
            IsAwaitingOAuthCallback = false;
        }

        [RelayCommand]
        public async Task CompleteOAuthCodeAsync()
        {
            if (SelectedConnector == null || string.IsNullOrWhiteSpace(OauthCodeInput)) return;
            var res = await _ipcClient.CompleteConnectorOAuthAsync(
                SelectedConnector.ConnectorId,
                ClientIdInput.Trim(),
                OauthCodeInput.Trim(),
                PendingOauthState);
            OauthCodeInput = string.Empty;
            if (res != null)
            {
                StatusMessage = $"OAuth connected for '{res.DisplayName}' in Windows DPAPI vault.";
                await RefreshConnectorsAsync();
            }
        }

        [RelayCommand]
        public async Task TestConnectionAsync()
        {
            if (SelectedConnector == null) return;
            var (ok, msg) = await _ipcClient.TestConnectorAsync(SelectedConnector.ConnectorId);
            StatusMessage = ok ? $"Test succeeded: {msg}" : $"Test failed: {msg}";
            await RefreshConnectorsAsync();
        }

        [RelayCommand]
        public async Task DisconnectAsync()
        {
            if (SelectedConnector == null) return;
            var res = await _ipcClient.DisconnectConnectorAsync(SelectedConnector.ConnectorId);
            if (res != null)
            {
                StatusMessage = $"Disconnected '{res.DisplayName}' and wiped DPAPI OAuth tokens.";
                await RefreshConnectorsAsync();
            }
        }
        public static bool IsSafeAuthorizeUri(string? rawUrl)
        {
            if (string.IsNullOrWhiteSpace(rawUrl) || !Uri.TryCreate(rawUrl.Trim(), UriKind.Absolute, out var uri))
                return false;
            if (string.Equals(uri.Scheme, Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase))
                return true;
            return string.Equals(uri.Scheme, Uri.UriSchemeHttp, StringComparison.OrdinalIgnoreCase) && uri.IsLoopback;
        }
    }
}
