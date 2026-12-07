// SON.Desktop/ViewModels/BrowserSessionsViewModel.cs — Isolated Chromium CDP Browser Sessions ViewModel
//
// Architectural role in SON.Desktop:
//   - Manages isolated Chromium DevTools Protocol (CDP) browser sessions (`browser.create_session`, `list_tabs`,
//     `inspect_tab`, `close_session`) that never import user cookies or credentials.
//   - Displays prompt-injection and CAPTCHA/MFA safety flags returned by PageObservationDto.
using System;
using System.Collections.ObjectModel;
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
    /// ViewModel for launching, inspecting, and closing isolated Chromium CDP browser sessions and tabs.
    /// </summary>
    public partial class BrowserSessionsViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;

        [ObservableProperty] private InstalledBrowserDto? selectedInstalledBrowser;
        [ObservableProperty] private bool launchHeadless = false;
        [ObservableProperty] private BrowserSessionDto? selectedSession;
        [ObservableProperty] private BrowserTabDto? selectedTab;
        [ObservableProperty] private PageObservationDto? currentObservation;
        [ObservableProperty] private bool isBusy = false;
        [ObservableProperty] private string statusBanner = "Isolated Chromium CDP profiles active (zero user cookies or credentials imported).";

        public ObservableCollection<InstalledBrowserDto> InstalledBrowsers { get; } = new();
        public ObservableCollection<BrowserSessionDto> Sessions { get; } = new();
        public ObservableCollection<BrowserTabDto> Tabs { get; } = new();

        public BrowserSessionsViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
        }

        /// <summary>Refreshes installed browsers and active isolated CDP sessions on navigation.</summary>
        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = RefreshStatusAsync();
        }

        [RelayCommand]
        public async Task RefreshStatusAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                StatusBanner = "Backend offline — Browser CDP service unreachable.";
                return;
            }

            IsBusy = true;
            try
            {
                var status = await _ipcClient.GetComputerUseStatusAsync();
                if (status == null) return;

                RunOnUi(() =>
                {
                    string? prevSid = SelectedSession?.SessionId;
                    InstalledBrowsers.Clear();
                    foreach (var b in status.InstalledBrowsers) InstalledBrowsers.Add(b);
                    SelectedInstalledBrowser ??= InstalledBrowsers.FirstOrDefault();

                    Sessions.Clear();
                    foreach (var s in status.BrowserSessions) Sessions.Add(s);

                    SelectedSession = !string.IsNullOrEmpty(prevSid)
                        ? Sessions.FirstOrDefault(s => s.SessionId == prevSid) ?? Sessions.FirstOrDefault()
                        : Sessions.FirstOrDefault();

                    StatusBanner = $"{InstalledBrowsers.Count} local Chromium browser(s) discovered · {Sessions.Count} active isolated session(s).";
                });
            }
            finally
            {
                IsBusy = false;
            }
        }

        partial void OnSelectedSessionChanged(BrowserSessionDto? value)
        {
            if (value != null && _ipcClient.IsConnected)
            {
                _ = LoadTabsForSelectedAsync(value);
            }
            else
            {
                Tabs.Clear();
                CurrentObservation = null;
            }
        }

        private async Task LoadTabsForSelectedAsync(BrowserSessionDto session)
        {
            var tabs = await _ipcClient.ListBrowserTabsAsync(session.SessionId);
            RunOnUi(() =>
            {
                Tabs.Clear();
                foreach (var t in tabs) Tabs.Add(t);
                SelectedTab = Tabs.FirstOrDefault(t => t.IsActive) ?? Tabs.FirstOrDefault();
            });
        }

        /// <summary>Launches a new isolated browser session using the selected browser kind and headless option.</summary>
        [RelayCommand]
        public async Task OpenSessionAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                StatusBanner = "Backend offline — cannot launch isolated browser session.";
                return;
            }

            IsBusy = true;
            try
            {
                string? preferred = SelectedInstalledBrowser?.Kind;
                var session = await _ipcClient.CreateBrowserSessionAsync(preferred, LaunchHeadless);
                if (session != null)
                {
                    StatusBanner = $"Opened isolated {session.BrowserKind} session {session.SessionId} (PID {session.Pid}).";
                    await RefreshStatusAsync();
                }
                else
                {
                    StatusBanner = "Failed to launch isolated browser session (verify Chromium binary is installed).";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        /// <summary>Captures a guarded DOM/accessibility observation for the chosen browser tab.</summary>
        [RelayCommand]
        public async Task SwitchAndInspectTabAsync(BrowserTabDto? tab)
        {
            var targetTab = tab ?? SelectedTab;
            if (SelectedSession == null || !_ipcClient.IsConnected) return;

            IsBusy = true;
            try
            {
                SelectedTab = targetTab;
                var obs = await _ipcClient.InspectBrowserTabAsync(SelectedSession.SessionId, targetTab?.TabId);
                if (obs != null)
                {
                    RunOnUi(() =>
                    {
                        CurrentObservation = obs;
                        StatusBanner = $"Observed {obs.Url} · {obs.SafetySummary}";
                    });
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        /// <summary>Terminates the selected isolated browser session and clears its tab/observation state.</summary>
        [RelayCommand]
        public async Task CloseSelectedSessionAsync(BrowserSessionDto? session)
        {
            var target = session ?? SelectedSession;
            if (target == null || !_ipcClient.IsConnected) return;

            bool ok = await _ipcClient.CloseBrowserSessionAsync(target.SessionId);
            if (ok)
            {
                RunOnUi(() =>
                {
                    Sessions.Remove(target);
                    if (SelectedSession?.SessionId == target.SessionId)
                    {
                        SelectedSession = Sessions.FirstOrDefault();
                        Tabs.Clear();
                        CurrentObservation = null;
                    }
                    StatusBanner = $"Closed isolated browser session {target.SessionId}.";
                });
            }
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
