// SON.Desktop/ViewModels/LiveComputerViewModel.cs — ViewModel for SON V7.0 Live Computer Intelligence.
// Consumes real `live.*` Named Pipe IPC endpoints and drives the transparent click-through LiveOverlayWindow.

using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;
using SON.Desktop.Views;

namespace SON.Desktop.ViewModels
{
    public sealed partial class LiveComputerViewModel : ViewModelBase, IDisposable
    {
        private readonly IIpcClient _ipc;
        private readonly DispatcherTimer? _pollTimer;
        private LiveOverlayWindow? _overlayWindow;
        private bool _disposed;
        private bool _isPolling;

        public LiveComputerViewModel(IIpcClient ipc)
        {
            _ipc = ipc;
            if (Application.Current?.Dispatcher != null)
            {
                _pollTimer = new DispatcherTimer(DispatcherPriority.Background, Application.Current.Dispatcher)
                {
                    Interval = TimeSpan.FromMilliseconds(1200)
                };
                _pollTimer.Tick += async (_, _) => await PollTickAsync();
            }
        }

        [ObservableProperty] private string sessionId = "None";
        [ObservableProperty] private string sessionState = "idle";
        [ObservableProperty] private bool isCaptureActive;
        [ObservableProperty] private bool isKillSwitchEngaged;
        [ObservableProperty] private bool isRecoveryRequired;
        [ObservableProperty] private bool isBusy;
        [ObservableProperty] private string statusBanner = "Live session idle. Screen capture is OFF until you start it.";
        [ObservableProperty] private string? privacyPausedReason;
        [ObservableProperty] private string activeWindowTitle = "—";
        [ObservableProperty] private string activeAppName = "—";
        [ObservableProperty] private string changeKind = "none";
        [ObservableProperty] private string uiSummary = string.Empty;
        [ObservableProperty] private string ocrText = string.Empty;
        [ObservableProperty] private string browserSummary = string.Empty;
        [ObservableProperty] private string visionSummary = string.Empty;
        [ObservableProperty] private BitmapImage? previewImage;
        [ObservableProperty] private string lastResponse = string.Empty;

        // Capture & Privacy Settings
        [ObservableProperty] private bool captureEnabled;
        [ObservableProperty] private string selectedTargetMode = "active_window";
        [ObservableProperty] private MonitorDescriptorDto? selectedMonitor;
        [ObservableProperty] private bool lowResourceMode;
        [ObservableProperty] private bool includeOcr = true;
        [ObservableProperty] private bool includeUia = true;
        [ObservableProperty] private bool includeBrowserDom = true;
        [ObservableProperty] private bool includeVisionModel;
        [ObservableProperty] private string excludedWindowsText = string.Empty;
        [ObservableProperty] private string allowAppsText = string.Empty;
        [ObservableProperty] private string denyAppsText = string.Empty;

        // Overlay Settings
        [ObservableProperty] private bool overlayEnabled;
        [ObservableProperty] private double overlayOpacity = 0.85;

        // Task & Voice Inputs
        [ObservableProperty] private string goalText = string.Empty;
        [ObservableProperty] private string voiceTranscriptInput = string.Empty;
        [ObservableProperty] private string lastPartialSummary = string.Empty;

        // Real Measured Latency Diagnostics
        [ObservableProperty] private double captureMs;
        [ObservableProperty] private double uiaMs;
        [ObservableProperty] private double ocrMs;
        [ObservableProperty] private double visionMs;
        [ObservableProperty] private double perceptionTotalMs;
        [ObservableProperty] private double actionMs;
        [ObservableProperty] private double verifyMs;
        [ObservableProperty] private double lastInterruptMs;
        [ObservableProperty] private ulong framesCaptured;
        [ObservableProperty] private ulong framesSkippedUnchanged;
        [ObservableProperty] private ulong framesDroppedStale;
        [ObservableProperty] private double effectiveFpsCap = 1.0;

        public ObservableCollection<string> TargetModes { get; } = new()
        {
            "active_window",
            "primary_desktop",
            "virtual_desktop",
            "monitor"
        };

        public ObservableCollection<MonitorDescriptorDto> Monitors { get; } = new();
        public ObservableCollection<LiveActionItemDto> RecentActions { get; } = new();
        public ObservableCollection<string> InjectionWarnings { get; } = new();
        public ObservableCollection<string> PendingApprovals { get; } = new();
        public ObservableCollection<LiveSessionSummaryDto> PersistedSessions { get; } = new();

        public async Task LoadAsync(CancellationToken cancellationToken = default)
        {
            if (!_ipc.IsConnected)
            {
                StatusBanner = "Backend IPC offline — start SON backend to use Live Computer Intelligence.";
                return;
            }
            try
            {
                var mons = await _ipc.ListLiveMonitorsAsync(cancellationToken);
                Monitors.Clear();
                foreach (var m in mons) Monitors.Add(m);
                SelectedMonitor ??= Monitors.FirstOrDefault(m => m.IsPrimary) ?? Monitors.FirstOrDefault();

                var snap = await _ipc.GetLiveStatusAsync(cancellationToken);
                if (snap != null) ApplySnapshot(snap);

                var hist = await _ipc.ListLiveSessionsAsync(15, cancellationToken);
                PersistedSessions.Clear();
                foreach (var s in hist) PersistedSessions.Add(s);
            }
            catch (Exception ex)
            {
                StatusBanner = $"Live status unavailable: {ex.Message}";
            }
        }

        [RelayCommand]
        public async Task RefreshStatusAsync() => await LoadAsync();

        [RelayCommand]
        public async Task StartSessionAsync()
        {
            IsBusy = true;
            try
            {
                var snap = await _ipc.StartLiveSessionAsync(BuildCaptureSettings(), BuildAudioSettings());
                if (snap != null)
                {
                    ApplySnapshot(snap);
                    StatusBanner = snap.CaptureActive
                        ? "Live session active — CAPTURING screen frames."
                        : "Live session started (screen capture paused; enable Capture toggle to see screen).";
                    _pollTimer?.Start();
                }
                else
                {
                    StatusBanner = "Failed to start live session (IPC unavailable).";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task PauseSessionAsync()
        {
            var snap = await _ipc.PauseLiveSessionAsync("Paused from Live workspace");
            if (snap != null) ApplySnapshot(snap);
            PreviewImage = null;
            HideOverlay();
            _pollTimer?.Stop();
            StatusBanner = "Live session paused. Ephemeral screenshot cleared.";
        }

        [RelayCommand]
        public async Task ResumeSessionAsync()
        {
            var snap = await _ipc.ResumeLiveSessionAsync();
            if (snap != null)
            {
                ApplySnapshot(snap);
                _pollTimer?.Start();
                StatusBanner = "Live session resumed.";
            }
            else
            {
                StatusBanner = "Cannot resume — kill switch may be engaged or no paused session exists.";
            }
        }

        [RelayCommand]
        public async Task TakeControlAsync()
        {
            var snap = await _ipc.TakeLiveControlAsync("User clicked Take Control");
            if (snap != null) ApplySnapshot(snap);
            PreviewImage = null;
            HideOverlay();
            _pollTimer?.Stop();
            StatusBanner = "Manual control active — automated input paused.";
        }

        [RelayCommand]
        public async Task StopSessionAsync()
        {
            var snap = await _ipc.StopLiveSessionAsync("Stopped from Live workspace");
            if (snap != null) ApplySnapshot(snap);
            PreviewImage = null;
            HideOverlay();
            _pollTimer?.Stop();
            StatusBanner = "Live session stopped. No frames retained.";
        }

        [RelayCommand]
        public async Task KillSwitchAsync()
        {
            _pollTimer?.Stop();
            PreviewImage = null;
            HideOverlay();
            var res = await _ipc.TriggerLiveKillSwitchAsync("User clicked emergency STOP button");
            if (res?.Snapshot != null) ApplySnapshot(res.Snapshot);
            StatusBanner = res?.Killed == true
                ? $"EMERGENCY STOP complete in {res.TotalKillMs:0.0}ms (turns={res.CancelledTurns}, workflows={res.CancelledWorkflows}, browsers={res.BrowserSessionsClosed})."
                : "Emergency STOP requested (backend IPC unavailable).";
        }

        [RelayCommand]
        public async Task AcknowledgeRecoveryAsync()
        {
            var snap = await _ipc.RecoverLiveSessionAsync();
            if (snap != null) ApplySnapshot(snap);
            await LoadAsync();
            StatusBanner = "Recovery acknowledged. No prior actions were auto-resumed.";
        }

        [RelayCommand]
        public async Task ApplySettingsAsync()
        {
            var snap = await _ipc.UpdateLiveSettingsAsync(BuildCaptureSettings(), BuildAudioSettings());
            if (snap != null)
            {
                ApplySnapshot(snap);
                if (!snap.CaptureActive) PreviewImage = null;
                SyncOverlay(snap);
                StatusBanner = "Live capture & privacy settings updated.";
            }
        }

        [RelayCommand]
        public async Task ObserveOnceAsync()
        {
            IsBusy = true;
            try
            {
                var obs = await _ipc.ObserveLiveOnceAsync(CaptureEnabled, IncludeVisionModel);
                if (obs != null)
                {
                    ApplyObservation(obs);
                    StatusBanner = $"Observed frame #{obs.FrameSeq} ({obs.ChangeKind}) in {obs.PerceptionMs:0.0}ms.";
                    if (CaptureEnabled) await RefreshPreviewAsync();
                }
                else
                {
                    StatusBanner = "Observation skipped or blocked by desktop privacy policy.";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task SubmitTaskAsync()
        {
            if (string.IsNullOrWhiteSpace(GoalText)) return;
            IsBusy = true;
            try
            {
                var res = await _ipc.SubmitLiveTaskAsync(GoalText.Trim());
                if (res != null)
                {
                    LastResponse = res.Response;
                    if (res.Snapshot != null) ApplySnapshot(res.Snapshot);
                    StatusBanner = $"Task {res.Status} (verified={res.Verified}, screen_changed={res.ScreenChanged}).";
                    if (CaptureEnabled) await RefreshPreviewAsync();
                }
                else
                {
                    StatusBanner = "Live task failed or IPC unavailable.";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task SendPartialTranscriptAsync()
        {
            if (string.IsNullOrWhiteSpace(VoiceTranscriptInput)) return;
            var prep = await _ipc.SendLivePartialTranscriptAsync(VoiceTranscriptInput.Trim());
            if (prep != null)
            {
                LastPartialSummary = $"Intent: {prep.CandidateIntent} | Tools: {string.Join(", ", prep.CandidateTools)} | Executed: {prep.ConsequentialExecuted}";
                if (!string.IsNullOrWhiteSpace(prep.InterruptionDetected))
                {
                    StatusBanner = $"Voice interruption detected in partial: {prep.InterruptionDetected}";
                    await LoadAsync();
                }
            }
        }

        [RelayCommand]
        public async Task SendVoiceCommandAsync()
        {
            if (string.IsNullOrWhiteSpace(VoiceTranscriptInput)) return;
            IsBusy = true;
            try
            {
                var res = await _ipc.SendLiveVoiceCommandAsync(VoiceTranscriptInput.Trim());
                if (res != null)
                {
                    LastResponse = res.Response;
                    if (res.Snapshot != null) ApplySnapshot(res.Snapshot);
                    StatusBanner = $"Voice command processed: {res.Status}";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task PushToTalkAsync()
        {
            IsBusy = true;
            try
            {
                StatusBanner = "Listening for voice command (autoChat disabled for safe interruption routing)...";
                var voice = await _ipc.VoiceListenAdvancedAsync(maxSeconds: 8, autoChat: false);
                if (!voice.Success || string.IsNullOrWhiteSpace(voice.Transcript))
                {
                    StatusBanner = "No speech recognized (offline Whisper model may not be installed).";
                    return;
                }
                VoiceTranscriptInput = voice.Transcript;
                await SendVoiceCommandAsync();
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public void HideOverlay()
        {
            OverlayEnabled = false;
            _overlayWindow?.Hide();
        }

        partial void OnOverlayEnabledChanged(bool value)
        {
            if (!value) _overlayWindow?.Hide();
            else SyncOverlay(null);
        }

        partial void OnOverlayOpacityChanged(double value)
        {
            if (OverlayEnabled && _overlayWindow != null)
            {
                _overlayWindow.Opacity = Math.Clamp(value, 0.15, 1.0);
            }
        }

        private async Task PollTickAsync()
        {
            if (_isPolling || !_ipc.IsConnected) return;
            _isPolling = true;
            try
            {
                var snap = await _ipc.GetLiveStatusAsync();
                if (snap != null)
                {
                    ApplySnapshot(snap);
                    if (snap.CaptureActive)
                    {
                        await RefreshPreviewAsync();
                    }
                    else
                    {
                        PreviewImage = null;
                    }
                }
            }
            catch { }
            finally
            {
                _isPolling = false;
            }
        }

        private async Task RefreshPreviewAsync()
        {
            var frame = await _ipc.GetLivePreviewAsync();
            if (frame == null || string.IsNullOrWhiteSpace(frame.DataBase64)) return;
            try
            {
                var bytes = Convert.FromBase64String(frame.DataBase64);
                var img = new BitmapImage();
                using var ms = new MemoryStream(bytes);
                img.BeginInit();
                img.CacheOption = BitmapCacheOption.OnLoad;
                img.StreamSource = ms;
                img.EndInit();
                img.Freeze();
                PreviewImage = img;
            }
            catch { }
        }

        internal void ApplySnapshot(LiveSessionSnapshotDto snap)
        {
            SessionId = snap.SessionId ?? "None";
            SessionState = snap.State;
            IsCaptureActive = snap.CaptureActive;
            IsKillSwitchEngaged = snap.KillSwitchEngaged;
            IsRecoveryRequired = string.Equals(snap.State, "recovery_required", StringComparison.OrdinalIgnoreCase);
            PrivacyPausedReason = snap.PrivacyPausedReason;
            CaptureEnabled = snap.CaptureSettings.CaptureEnabled;
            LowResourceMode = snap.CaptureSettings.LowResourceMode;
            IncludeOcr = snap.CaptureSettings.IncludeOcr;
            IncludeUia = snap.CaptureSettings.IncludeUia;
            IncludeBrowserDom = snap.CaptureSettings.IncludeBrowserDom;
            IncludeVisionModel = snap.CaptureSettings.IncludeVisionModel;
            OverlayEnabled = snap.CaptureSettings.OverlayEnabled;
            OverlayOpacity = snap.CaptureSettings.OverlayOpacity;

            CaptureMs = snap.Latency.CaptureMs;
            UiaMs = snap.Latency.UiaMs;
            OcrMs = snap.Latency.OcrMs;
            VisionMs = snap.Latency.VisionMs;
            PerceptionTotalMs = snap.Latency.PerceptionTotalMs;
            ActionMs = snap.Latency.ActionMs;
            VerifyMs = snap.Latency.VerifyMs;
            LastInterruptMs = snap.Latency.LastInterruptMs;
            FramesCaptured = snap.Latency.FramesCaptured;
            FramesSkippedUnchanged = snap.Latency.FramesSkippedUnchanged;
            FramesDroppedStale = snap.Latency.FramesDroppedStale;
            EffectiveFpsCap = snap.Latency.EffectiveFpsCap;

            if (snap.LastObservation != null) ApplyObservation(snap.LastObservation);

            RecentActions.Clear();
            foreach (var a in snap.RecentActions.AsEnumerable().Reverse().Take(30)) RecentActions.Add(a);

            InjectionWarnings.Clear();
            foreach (var w in snap.InjectionWarnings) InjectionWarnings.Add(w);

            PendingApprovals.Clear();
            foreach (var p in snap.PendingApprovalIds) PendingApprovals.Add(p);

            SyncOverlay(snap);
        }

        private void ApplyObservation(DesktopObservationDto obs)
        {
            ActiveWindowTitle = obs.Window?.Title ?? "—";
            ActiveAppName = obs.Window?.ProcessName ?? "—";
            ChangeKind = obs.ChangeKind;
            UiSummary = obs.UiSummary;
            OcrText = obs.OcrText;
            BrowserSummary = obs.BrowserSummary;
            VisionSummary = obs.VisionSummary;
        }

        private void SyncOverlay(LiveSessionSnapshotDto? snap)
        {
            if (Application.Current?.Dispatcher == null) return;
            if (!OverlayEnabled)
            {
                _overlayWindow?.Hide();
                return;
            }
            _overlayWindow ??= new LiveOverlayWindow();
            _overlayWindow.ApplyHint(
                enabled: true,
                opacity: OverlayOpacity,
                captureActive: snap?.CaptureActive ?? IsCaptureActive,
                sessionState: snap?.State ?? SessionState,
                hint: snap?.OverlayHint);
        }

        private LiveCaptureSettingsDto BuildCaptureSettings() => new()
        {
            CaptureEnabled = CaptureEnabled,
            Target = new LiveCaptureTargetDto
            {
                Mode = SelectedTargetMode,
                DeviceName = SelectedTargetMode == "monitor" ? SelectedMonitor?.DeviceName : null,
            },
            LowResourceMode = LowResourceMode,
            IncludeOcr = IncludeOcr,
            IncludeUia = IncludeUia,
            IncludeBrowserDom = IncludeBrowserDom,
            IncludeVisionModel = IncludeVisionModel,
            ExcludedWindows = SplitCsv(ExcludedWindowsText),
            AllowApps = SplitCsv(AllowAppsText),
            DenyApps = SplitCsv(DenyAppsText),
            OverlayEnabled = OverlayEnabled,
            OverlayOpacity = Math.Clamp(OverlayOpacity, 0.15, 1.0),
        };

        private static LiveAudioSettingsDto BuildAudioSettings() => new()
        {
            ListeningEnabled = false,
            EchoSuppressionEnabled = true,
            TtsFeedbackEnabled = false,
            Language = "auto",
        };

        private static List<string> SplitCsv(string raw) =>
            raw.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
               .Where(s => !string.IsNullOrWhiteSpace(s))
               .ToList();

        public void Dispose()
        {
            if (_disposed) return;
            _disposed = true;
            _pollTimer?.Stop();
            _overlayWindow?.Close();
            _overlayWindow = null;
        }
    }
}
