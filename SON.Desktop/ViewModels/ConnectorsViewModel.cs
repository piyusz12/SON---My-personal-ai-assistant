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
        [ObservableProperty] private bool readOnlyMode = true;
        [ObservableProperty] private string statusMessage = string.Empty;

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
            AccountLabelInput = value.AccountLabel ?? string.Empty;
            PersonalTokenInput = string.Empty;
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
            SelectedConnector.ClientId = ClientIdInput.Trim();
            SelectedConnector.ReadOnly = ReadOnlyMode;
            var updated = await _ipcClient.ConfigureConnectorAsync(SelectedConnector);
            if (updated != null)
            {
                StatusMessage = $"Updated '{updated.DisplayName}' permissions (Read-Only: {updated.ReadOnly}).";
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
            var pkce = await _ipcClient.BeginConnectorOAuthAsync(
                SelectedConnector.ConnectorId,
                ClientIdInput.Trim(),
                "http://127.0.0.1:49210/oauth/callback");
            if (pkce != null)
            {
                PendingOauthState = pkce.State;
                AuthorizeUrl = pkce.AuthorizeUrl;
                StatusMessage = "OAuth PKCE session initialized. Complete consent in browser and paste the authorization code below.";
                try { Process.Start(new ProcessStartInfo(pkce.AuthorizeUrl) { UseShellExecute = true }); } catch { }
            }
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
    }
}
