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

        // SON V8.2 Project Skydive Multimodal Session State
        [ObservableProperty] private string activityState = "idle";
        [ObservableProperty] private string activityLabel = "Idle";
        [ObservableProperty] private bool micMuted;
        [ObservableProperty] private bool speakReplies;
        [ObservableProperty] private bool forceVisionOnAsk;
        [ObservableProperty] private string multimodalQuestion = string.Empty;
        [ObservableProperty] private string activeModelDisplay = "None";
        [ObservableProperty] private string inferenceStatus = "idle";
        [ObservableProperty] private ulong swapCount;
        [ObservableProperty] private int queueDepth;
        [ObservableProperty] private ulong droppedAudioChunks;
        [ObservableProperty] private ulong droppedVisualFrames;
        [ObservableProperty] private ulong visionSkippedCount;
        [ObservableProperty] private string vramDisplay = "N/A";
        [ObservableProperty] private string gpuUtilDisplay = "N/A";
        [ObservableProperty] private string ramDisplay = "N/A";
        [ObservableProperty] private string gpuTempDisplay = "N/A";
        [ObservableProperty] private string lastChangeSummary = string.Empty;
        [ObservableProperty] private string lastModelUsed = string.Empty;
        [ObservableProperty] private string screenStatusLabel = "Screen OFF";
        [ObservableProperty] private string micStatusLabel = "Mic Ready";

        // SON V8.3 Demonstrable Multimodal Workflow State
        [ObservableProperty] private string selectedWorkflowKind = "browser_markdown";
        [ObservableProperty] private string workflowGoalText = "Look at the browser page I currently have open. Extract its important information, create a well-structured Markdown summary, save it in my selected folder, and show me the saved file.";
        [ObservableProperty] private string outputFolder = string.Empty;
        [ObservableProperty] private string outputFilename = "browser_summary.md";
        [ObservableProperty] private string documentPath = string.Empty;
        [ObservableProperty] private bool hasPendingPlan;
        [ObservableProperty] private bool hasPendingApproval;
        [ObservableProperty] private string pendingPlanId = string.Empty;
        [ObservableProperty] private string pendingApprovalId = string.Empty;
        [ObservableProperty] private string pendingPlanSource = string.Empty;
        [ObservableProperty] private string pendingProposedPath = string.Empty;
        [ObservableProperty] private string pendingContentPreview = string.Empty;
        [ObservableProperty] private string pendingPlanStatus = string.Empty;
        [ObservableProperty] private bool hasVerifiedArtifact;
        [ObservableProperty] private string verifiedArtifactPath = string.Empty;
        [ObservableProperty] private string verifiedArtifactDetail = string.Empty;
        [ObservableProperty] private string verifiedArtifactPreview = string.Empty;
        [ObservableProperty] private string workflowStageText = "Idle";

        // SON V8.3.1 Policy-Gated Browser Session & Navigation State
        [ObservableProperty] private string browserUrl = string.Empty;
        [ObservableProperty] private string activeBrowserSessionId = string.Empty;
        [ObservableProperty] private string activeBrowserUrl = string.Empty;
        [ObservableProperty] private string browserStatusText = "No active CDP browser session.";
        [ObservableProperty] private bool requireBrowserCdp;

        // SON V8.4 Autonomous Multi-Application Computer Use State
        [ObservableProperty] private string selectedMultiAppKind = "browser_explorer_notepad";
        [ObservableProperty] private string multiAppActiveApp = "—";
        [ObservableProperty] private string multiAppForegroundWindow = "—";
        [ObservableProperty] private string multiAppPerceptionSource = "—";
        [ObservableProperty] private string multiAppTaskStatus = "idle";
        [ObservableProperty] private string multiAppDialogAlertText = string.Empty;
        [ObservableProperty] private bool hasMultiAppDialogAlert;
        [ObservableProperty] private string multiAppRecoveryNote = string.Empty;
        [ObservableProperty] private bool hasMultiAppRecovery;
        [ObservableProperty] private bool hasMultiAppTask;
        [ObservableProperty] private bool hasMultiAppApproval;
        [ObservableProperty] private string multiAppApprovalPreview = string.Empty;
        [ObservableProperty] private string multiAppApprovalDigest = string.Empty;

        public ObservableCollection<string> MultiAppKinds { get; } = new()
        {
            "browser_explorer_notepad",
            "explorer_document_summary",
            "cross_app_transfer"
        };
        public ObservableCollection<MultiAppStepDto> MultiAppSteps { get; } = new();

        public ObservableCollection<string> WorkflowKinds { get; } = new()
        {
            "browser_markdown",
            "visual_assist",
            "document_summary"
        };
        public ObservableCollection<WorkflowStepSummaryDto> PlanSteps { get; } = new();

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
        public ObservableCollection<TranscriptEntryDto> TranscriptFeed { get; } = new();
        public ObservableCollection<VisualObservationNoteDto> VisualObservationFeed { get; } = new();
        public ObservableCollection<AssistantResponseEntryDto> AssistantResponseFeed { get; } = new();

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

                var mm = await _ipc.GetMultimodalStatusAsync(cancellationToken);
                if (mm != null) ApplyMultimodalStatus(mm);

                var mapp = await _ipc.GetMultiAppStatusAsync(cancellationToken);
                if (mapp != null) ApplyMultiAppStatus(mapp);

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
            ActiveBrowserSessionId = string.Empty;
            ActiveBrowserUrl = string.Empty;
            RequireBrowserCdp = false;
            ActivityState = "interrupted";
            ActivityLabel = "Interrupted";
            WorkflowStageText = "Interrupted";
            BrowserStatusText = "CDP browser closed by Kill Switch.";
            MultiAppTaskStatus = "cancelled";
            HasMultiAppApproval = false;
            MultiAppApprovalPreview = string.Empty;
            MultiAppApprovalDigest = string.Empty;
            HasMultiAppDialogAlert = false;
            MultiAppDialogAlertText = string.Empty;
            // Immediately reflect cancellation on non-terminal step rows so they never linger stale
            // as `waiting_for_approval` / `pending` until the next background poll tick.
            if (MultiAppSteps.Count > 0)
            {
                var updated = MultiAppSteps.Select(s =>
                {
                    if (!string.Equals(s.Status, "completed", StringComparison.OrdinalIgnoreCase)
                        && !string.Equals(s.Status, "failed", StringComparison.OrdinalIgnoreCase)
                        && !string.Equals(s.Status, "cancelled", StringComparison.OrdinalIgnoreCase))
                    {
                        s.Status = "cancelled";
                    }
                    return s;
                }).ToList();
                MultiAppSteps.Clear();
                foreach (var s in updated) MultiAppSteps.Add(s);
            }
            if (res?.Snapshot != null) ApplySnapshot(res.Snapshot);
            await RefreshMultiAppStatusAsync();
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

        [RelayCommand]
        public async Task ToggleMicMuteAsync()
        {
            var next = !MicMuted;
            MicMuted = next;
            MicStatusLabel = next ? "Mic Muted" : "Mic Ready";
            var mm = await _ipc.SetLiveMicMutedAsync(next);
            if (mm != null) ApplyMultimodalStatus(mm);
            StatusBanner = next ? "Microphone muted — audio chunks cleared." : "Microphone unmuted.";
        }

        [RelayCommand]
        public async Task StopGenerationAsync()
        {
            var mm = await _ipc.StopLiveGenerationAsync();
            if (mm != null) ApplyMultimodalStatus(mm);
            StatusBanner = "Stopped active generation while keeping Live Session available.";
        }

        [RelayCommand]
        public async Task AskMultimodalAsync()
        {
            var q = MultimodalQuestion?.Trim();
            if (string.IsNullOrWhiteSpace(q)) return;
            IsBusy = true;
            try
            {
                ActivityLabel = ForceVisionOnAsk ? "Understanding" : "Planning";
                var res = await _ipc.AskMultimodalAsync(q, speak: SpeakReplies, forceVision: ForceVisionOnAsk, source: "text", mode: "auto");
                if (res != null)
                {
                    LastResponse = res.Response;
                    LastModelUsed = res.ModelUsed ?? string.Empty;
                    if (res.Snapshot != null) ApplySnapshot(res.Snapshot);
                    if (res.Multimodal != null) ApplyMultimodalStatus(res.Multimodal);
                    var vTag = res.VisionTriggered ? "vision=ON" : $"vision=skip({res.VisionReason ?? "cached"})";
                    var swapTag = res.SwappedModel ? ", swapped" : string.Empty;
                    StatusBanner = $"Answered via {res.ModelUsed ?? "local model"} in {res.LatencyMs:0} ms ({vTag}{swapTag})."
                        + (string.IsNullOrWhiteSpace(res.TtsWarning) ? string.Empty : $" [{res.TtsWarning}]");
                    MultimodalQuestion = string.Empty;
                    if (CaptureEnabled) await RefreshPreviewAsync();
                }
                else
                {
                    StatusBanner = "Multimodal ask failed or local Ollama is unavailable.";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public void BrowseOutputFolder()
        {
            var dlg = new Microsoft.Win32.OpenFolderDialog
            {
                Title = "Select destination folder for SON Markdown summary"
            };
            if (dlg.ShowDialog() == true && !string.IsNullOrWhiteSpace(dlg.FolderName))
            {
                OutputFolder = dlg.FolderName;
            }
        }

        [RelayCommand]
        public void BrowseDocumentFile()
        {
            var dlg = new Microsoft.Win32.OpenFileDialog
            {
                Title = "Select document to summarize",
                Filter = "Text & Markdown (*.txt;*.md;*.rs;*.cs;*.py;*.log;*.json)|*.txt;*.md;*.rs;*.cs;*.py;*.log;*.json|All files (*.*)|*.*"
            };
            if (dlg.ShowDialog() == true && !string.IsNullOrWhiteSpace(dlg.FileName))
            {
                DocumentPath = dlg.FileName;
                SelectedWorkflowKind = "document_summary";
            }
        }

        [RelayCommand]
        public async Task PlanWorkflowAsync()
        {
            if (string.IsNullOrWhiteSpace(WorkflowGoalText))
            {
                StatusBanner = "Enter a workflow goal first.";
                return;
            }
            if ((SelectedWorkflowKind == "browser_markdown" || SelectedWorkflowKind == "document_summary")
                && string.IsNullOrWhiteSpace(OutputFolder))
            {
                StatusBanner = "Choose an explicit destination folder before creating a summary file.";
                return;
            }
            IsBusy = true;
            try
            {
                WorkflowStageText = "Planning";
                ActivityLabel = "Planning";
                StatusBanner = $"Observing & planning {SelectedWorkflowKind} via local Ollama...";
                var res = await _ipc.PlanLiveWorkflowAsync(
                    goal: WorkflowGoalText.Trim(),
                    workflowKind: SelectedWorkflowKind,
                    outputFolder: string.IsNullOrWhiteSpace(OutputFolder) ? null : OutputFolder.Trim(),
                    filename: string.IsNullOrWhiteSpace(OutputFilename) ? null : OutputFilename.Trim(),
                    documentPath: string.IsNullOrWhiteSpace(DocumentPath) ? null : DocumentPath.Trim(),
                    forceVision: ForceVisionOnAsk,
                    source: "text",
                    useLlm: true,
                    browserSessionId: string.IsNullOrWhiteSpace(ActiveBrowserSessionId) ? null : ActiveBrowserSessionId,
                    requireBrowserCdp: RequireBrowserCdp && SelectedWorkflowKind == "browser_markdown");
                if (res != null)
                {
                    if (res.Snapshot != null) ApplySnapshot(res.Snapshot);
                    if (res.Multimodal != null) ApplyMultimodalStatus(res.Multimodal);
                    var injNote = res.PromptInjectionDetected ? " [Untrusted prompt-injection indicator fenced]" : string.Empty;
                    StatusBanner = $"Plan ready ({res.ModelUsed ?? "local"}) in {res.PlanningMs:0} ms — review destination and approve before writing.{injNote}";
                }
                else
                {
                    WorkflowStageText = "Error";
                    StatusBanner = "Workflow planning failed (check backend IPC, local Ollama, and selected folder).";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task ApproveWorkflowAsync()
        {
            if (!HasPendingApproval) return;
            IsBusy = true;
            try
            {
                WorkflowStageText = "Executing";
                ActivityLabel = "Executing";
                var res = await _ipc.ResolveLiveWorkflowApprovalAsync(PendingPlanId, PendingApprovalId, approved: true);
                if (res != null)
                {
                    if (res.Snapshot != null) ApplySnapshot(res.Snapshot);
                    if (res.Multimodal != null) ApplyMultimodalStatus(res.Multimodal);
                    StatusBanner = res.Verified
                        ? $"Completed & verified in {res.ExecutionMs:0} ms write + {res.VerifyMs:0} ms read-back."
                        : $"Workflow resolved with status: {res.Status} (verified={res.Verified}).";
                }
                else
                {
                    StatusBanner = "Approval execution failed or Kill Switch is engaged.";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task RejectWorkflowAsync()
        {
            if (!HasPendingPlan) return;
            IsBusy = true;
            try
            {
                var res = await _ipc.ResolveLiveWorkflowApprovalAsync(PendingPlanId, PendingApprovalId, approved: false);
                if (res != null)
                {
                    if (res.Snapshot != null) ApplySnapshot(res.Snapshot);
                    if (res.Multimodal != null) ApplyMultimodalStatus(res.Multimodal);
                    StatusBanner = "Plan rejected — no files or external state were modified.";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public void OpenVerifiedArtifact()
        {
            if (string.IsNullOrWhiteSpace(VerifiedArtifactPath) || !File.Exists(VerifiedArtifactPath)) return;
            try
            {
                System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo
                {
                    FileName = VerifiedArtifactPath,
                    UseShellExecute = true
                });
            }
            catch { }
        }

        [RelayCommand]
        public void OpenVerifiedArtifactFolder()
        {
            if (string.IsNullOrWhiteSpace(VerifiedArtifactPath)) return;
            var dir = Path.GetDirectoryName(VerifiedArtifactPath);
            if (string.IsNullOrWhiteSpace(dir) || !Directory.Exists(dir)) return;
            try
            {
                System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo
                {
                    FileName = "explorer.exe",
                    Arguments = $"/select,\"{VerifiedArtifactPath}\"",
                    UseShellExecute = true
                });
            }
            catch { }
        }

        [RelayCommand]
        public async Task NavigateBrowserAsync()
        {
            var rawUrl = BrowserUrl?.Trim();
            if (string.IsNullOrWhiteSpace(rawUrl))
            {
                BrowserStatusText = "Enter an http:// or https:// URL first.";
                return;
            }
            IsBusy = true;
            try
            {
                if (string.IsNullOrWhiteSpace(ActiveBrowserSessionId))
                {
                    var localOrigins = new List<string>();
                    var domains = new List<string>();
                    if (Uri.TryCreate(rawUrl, UriKind.Absolute, out var parsed)
                        && (parsed.Scheme == Uri.UriSchemeHttp || parsed.Scheme == Uri.UriSchemeHttps))
                    {
                        if (parsed.IsLoopback)
                        {
                            localOrigins.Add($"{parsed.Host}:{parsed.Port}");
                        }
                    }
                    var created = await _ipc.CreateBrowserSessionWithPolicyAsync(headless: true, localOrigins, domains);
                    if (created == null || string.IsNullOrWhiteSpace(created.SessionId))
                    {
                        BrowserStatusText = "Failed to start CDP browser session.";
                        return;
                    }
                    ActiveBrowserSessionId = created.SessionId;
                }

                BrowserStatusText = $"Navigating via policy-gated browser.navigate...";
                var nav = await _ipc.NavigateBrowserAsync(ActiveBrowserSessionId, rawUrl);
                if (nav != null && string.Equals(nav.Status, "SUCCESS", StringComparison.OrdinalIgnoreCase))
                {
                    ActiveBrowserUrl = nav.FinalUrl;
                    RequireBrowserCdp = true;
                    BrowserStatusText = $"Loaded: {nav.Title} ({nav.FinalUrl}) in {nav.NavMs:0} ms"
                        + (nav.PromptInjectionDetected ? " [Injection indicator fenced]" : string.Empty);
                    StatusBanner = BrowserStatusText;
                }
                else
                {
                    BrowserStatusText = $"Navigation blocked/failed: {nav?.Message ?? "Policy rejection or invalid URL."}";
                    StatusBanner = BrowserStatusText;
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task CloseBrowserAsync()
        {
            if (string.IsNullOrWhiteSpace(ActiveBrowserSessionId)) return;
            var sid = ActiveBrowserSessionId;
            ActiveBrowserSessionId = string.Empty;
            ActiveBrowserUrl = string.Empty;
            RequireBrowserCdp = false;
            await _ipc.CloseBrowserSessionAsync(sid);
            BrowserStatusText = "CDP browser session closed.";
        }

        [RelayCommand]
        public async Task RefreshMultiAppStatusAsync()
        {
            if (!_ipc.IsConnected) return;
            var st = await _ipc.GetMultiAppStatusAsync();
            if (st != null) ApplyMultiAppStatus(st);
        }

        [RelayCommand]
        public async Task PlanMultiAppAsync()
        {
            if (string.IsNullOrWhiteSpace(WorkflowGoalText))
            {
                StatusBanner = "Enter a task goal before planning a multi-app workflow.";
                return;
            }
            if (SelectedMultiAppKind != "cross_app_transfer" && string.IsNullOrWhiteSpace(OutputFolder))
            {
                StatusBanner = "Choose an explicit destination folder for multi-app output first.";
                return;
            }
            IsBusy = true;
            try
            {
                MultiAppTaskStatus = "planning";
                StatusBanner = $"Planning V8.4 multi-app task ({SelectedMultiAppKind})...";
                var res = await _ipc.PlanMultiAppAsync(
                    goal: WorkflowGoalText.Trim(),
                    workflowKind: SelectedMultiAppKind,
                    outputFolder: string.IsNullOrWhiteSpace(OutputFolder) ? null : OutputFolder.Trim(),
                    filename: string.IsNullOrWhiteSpace(OutputFilename) ? null : OutputFilename.Trim(),
                    documentPath: string.IsNullOrWhiteSpace(DocumentPath) ? null : DocumentPath.Trim(),
                    browserSessionId: string.IsNullOrWhiteSpace(ActiveBrowserSessionId) ? null : ActiveBrowserSessionId,
                    useLlm: true);
                if (res?.Task != null)
                {
                    ApplyMultiAppTask(res.Task);
                    StatusBanner = res.Status == "NEEDS_USER_INTERVENTION"
                        ? "Multi-app task paused: unexpected dialog detected. User decision required."
                        : $"Multi-app plan ready ({res.ModelUsed ?? "local"}) in {res.PlanningMs:0} ms — review and approve.";
                }
                else
                {
                    MultiAppTaskStatus = "error";
                    StatusBanner = $"Multi-app planning failed: {res?.Error ?? "check active browser/document/folder."}";
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task ApproveMultiAppAsync()
        {
            if (!HasMultiAppApproval) return;
            IsBusy = true;
            try
            {
                var res = await _ipc.ResolveMultiAppApprovalAsync(approved: true, openNotepad: true);
                if (res?.Task != null) ApplyMultiAppTask(res.Task);
                StatusBanner = res?.Status switch
                {
                    "COMPLETED" => $"Multi-app task completed & verified in {res.ExecutionMs:0} ms (+{res.VerifyMs:0} ms verify).",
                    "NEEDS_USER_INTERVENTION" => $"Multi-app task paused safely: {res.Error ?? res.DialogAlert?.Reason ?? "user decision required."}",
                    _ => $"Multi-app execution status: {res?.Status ?? "ERROR"} ({res?.Error ?? "no details"})."
                };
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task RejectMultiAppAsync()
        {
            if (!HasMultiAppTask) return;
            IsBusy = true;
            try
            {
                var res = await _ipc.ResolveMultiAppApprovalAsync(approved: false, openNotepad: false);
                if (res?.Task != null) ApplyMultiAppTask(res.Task);
                StatusBanner = "Multi-app task rejected — no consequential actions executed.";
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task CancelMultiAppAsync()
        {
            var res = await _ipc.CancelMultiAppAsync();
            if (res?.Task != null) ApplyMultiAppTask(res.Task);
            else
            {
                MultiAppTaskStatus = "cancelled";
                HasMultiAppApproval = false;
            }
            StatusBanner = "Multi-app task cancelled.";
        }

        [RelayCommand]
        public async Task RecoverMultiAppAsync()
        {
            var res = await _ipc.RecoverMultiAppAsync();
            if (res?.Task != null) ApplyMultiAppTask(res.Task);
            HasMultiAppRecovery = false;
            MultiAppRecoveryNote = string.Empty;
            StatusBanner = $"Acknowledged {res?.ClearedTasks ?? 0} interrupted multi-app checkpoint(s).";
        }

        [RelayCommand]
        public void UseVoiceTranscriptAsWorkflowGoal()
        {
            if (string.IsNullOrWhiteSpace(VoiceTranscriptInput)) return;
            WorkflowGoalText = VoiceTranscriptInput.Trim();
            StatusBanner = "Copied reviewed voice transcript into Workflow Goal — review before clicking Plan Workflow.";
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
                var mm = await _ipc.GetMultimodalStatusAsync();
                if (mm != null) ApplyMultimodalStatus(mm);
                var mapp = await _ipc.GetMultiAppStatusAsync();
                if (mapp != null) ApplyMultiAppStatus(mapp);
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
            ScreenStatusLabel = snap.CaptureActive ? "Screen LIVE" : "Screen OFF";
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
            MicMuted = snap.AudioSettings.MicMuted;
            MicStatusLabel = snap.AudioSettings.MicMuted ? "Mic Muted" : "Mic Ready";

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

        internal void ApplyMultimodalStatus(MultimodalStatusDto mm)
        {
            ActivityState = mm.ActivityState;
            ActivityLabel = string.IsNullOrWhiteSpace(mm.ActivityLabel) ? mm.ActivityState : mm.ActivityLabel;
            MicMuted = mm.MicMuted;
            MicStatusLabel = mm.MicMuted ? "Mic Muted" : "Mic Ready";
            LastChangeSummary = mm.LastChangeSummary;

            var s = mm.Scheduler;
            ActiveModelDisplay = string.IsNullOrWhiteSpace(s.ActiveModel) ? "None" : s.ActiveModel!;
            InferenceStatus = string.IsNullOrWhiteSpace(s.InferenceStatus) ? "idle" : s.InferenceStatus;
            SwapCount = s.SwapCount;
            QueueDepth = s.QueueDepth;
            DroppedAudioChunks = s.DroppedAudioChunks;
            DroppedVisualFrames = s.DroppedVisualFrames;
            VisionSkippedCount = s.VisionSkippedUnchanged;
            VramDisplay = s.VramUsedMib.HasValue && s.VramTotalMib.HasValue
                ? $"{s.VramUsedMib.Value} / {s.VramTotalMib.Value} MiB"
                : "N/A";
            GpuUtilDisplay = s.GpuUtilPct.HasValue ? $"{s.GpuUtilPct.Value}%" : "N/A";
            RamDisplay = s.SystemRamUsedMb.HasValue && s.SystemRamTotalMb.HasValue
                ? $"{s.SystemRamUsedMb.Value / 1024.0:0.0} / {s.SystemRamTotalMb.Value / 1024.0:0.0} GB"
                : "N/A";
            GpuTempDisplay = s.GpuTempC.HasValue ? $"{s.GpuTempC.Value:0} °C" : "N/A";
            WorkflowStageText = ActivityLabel;

            // Sync Pending Plan & Approval state
            PlanSteps.Clear();
            if (mm.PendingPlan != null)
            {
                HasPendingPlan = true;
                PendingPlanId = mm.PendingPlan.PlanId;
                PendingApprovalId = mm.PendingPlan.ApprovalId ?? string.Empty;
                PendingPlanSource = $"{mm.PendingPlan.SourceKind}: {mm.PendingPlan.SourceLabel}";
                PendingProposedPath = mm.PendingPlan.ProposedPath ?? "(read-only — no file write)";
                PendingContentPreview = mm.PendingPlan.ContentPreview;
                PendingPlanStatus = mm.PendingPlan.Status;
                HasPendingApproval = mm.PendingPlan.RequiresApproval
                    && string.Equals(mm.PendingPlan.Status, "waiting_for_approval", StringComparison.OrdinalIgnoreCase);
                foreach (var st in mm.PendingPlan.Steps) PlanSteps.Add(st);
            }
            else
            {
                HasPendingPlan = false;
                HasPendingApproval = false;
                PendingPlanId = string.Empty;
                PendingApprovalId = string.Empty;
                PendingPlanSource = string.Empty;
                PendingProposedPath = string.Empty;
                PendingContentPreview = string.Empty;
                PendingPlanStatus = string.Empty;
            }

            if (mm.LastArtifact != null && !string.IsNullOrWhiteSpace(mm.LastArtifact.Path))
            {
                HasVerifiedArtifact = true;
                VerifiedArtifactPath = mm.LastArtifact.Path;
                VerifiedArtifactDetail = mm.LastArtifact.VerificationDetail;
                VerifiedArtifactPreview = mm.LastArtifact.SummaryPreview;
            }
            else
            {
                HasVerifiedArtifact = false;
                VerifiedArtifactPath = string.Empty;
                VerifiedArtifactDetail = string.Empty;
                VerifiedArtifactPreview = string.Empty;
            }

            TranscriptFeed.Clear();
            foreach (var t in mm.RecentTranscripts.AsEnumerable().Reverse().Take(12)) TranscriptFeed.Add(t);

            VisualObservationFeed.Clear();
            foreach (var o in mm.RecentVisualObservations.AsEnumerable().Reverse().Take(8)) VisualObservationFeed.Add(o);

            AssistantResponseFeed.Clear();
            foreach (var r in mm.RecentResponses.AsEnumerable().Reverse().Take(12)) AssistantResponseFeed.Add(r);
        }

        internal void ApplyMultiAppStatus(MultiAppStatusDto st)
        {
            MultiAppActiveApp = string.IsNullOrWhiteSpace(st.ActiveAppLabel) ? st.ActiveApp : st.ActiveAppLabel;
            MultiAppForegroundWindow = string.IsNullOrWhiteSpace(st.ForegroundWindow) ? "—" : st.ForegroundWindow;
            if (st.DialogAlert != null)
            {
                HasMultiAppDialogAlert = true;
                MultiAppDialogAlertText = $"{st.DialogAlert.Title}: {st.DialogAlert.Reason}";
            }
            else if (st.Task?.DialogAlert == null)
            {
                HasMultiAppDialogAlert = false;
                MultiAppDialogAlertText = string.Empty;
            }
            if (st.RecoveryRequiredCount > 0 && st.Task == null)
            {
                HasMultiAppRecovery = true;
                MultiAppRecoveryNote = $"{st.RecoveryRequiredCount} interrupted multi-app task(s) need acknowledgement before resuming.";
            }
            if (st.Task != null) ApplyMultiAppTask(st.Task);
        }

        internal void ApplyMultiAppTask(MultiAppTaskDto task)
        {
            HasMultiAppTask = true;
            MultiAppTaskStatus = task.Status;
            MultiAppPerceptionSource = string.IsNullOrWhiteSpace(task.PerceptionSource) ? "—" : task.PerceptionSource;
            HasMultiAppApproval = string.Equals(task.Status, "waiting_for_approval", StringComparison.OrdinalIgnoreCase);
            MultiAppApprovalPreview = task.ApprovalPreview ?? string.Empty;
            MultiAppApprovalDigest = !string.IsNullOrWhiteSpace(task.ContentSha256)
                ? $"SHA-256: {task.ContentSha256[..Math.Min(16, task.ContentSha256.Length)]}…"
                : string.Empty;
            if (!string.IsNullOrWhiteSpace(task.ActiveApp)) MultiAppActiveApp = task.ActiveApp;
            if (!string.IsNullOrWhiteSpace(task.ForegroundWindow)) MultiAppForegroundWindow = task.ForegroundWindow;
            if (task.DialogAlert != null)
            {
                HasMultiAppDialogAlert = true;
                MultiAppDialogAlertText = $"{task.DialogAlert.Title}: {task.DialogAlert.Reason}";
            }
            else
            {
                HasMultiAppDialogAlert = false;
                MultiAppDialogAlertText = string.Empty;
            }
            if (!string.IsNullOrWhiteSpace(task.RecoveryNote) || string.Equals(task.Status, "recovery_required", StringComparison.OrdinalIgnoreCase))
            {
                HasMultiAppRecovery = true;
                MultiAppRecoveryNote = task.RecoveryNote ?? "Task interrupted before completion — inspect state before re-running.";
            }
            else
            {
                HasMultiAppRecovery = false;
                MultiAppRecoveryNote = string.Empty;
            }
            MultiAppSteps.Clear();
            foreach (var step in task.Steps) MultiAppSteps.Add(step);
        }

        private LiveAudioSettingsDto BuildAudioSettings() => new()
        {
            ListeningEnabled = !MicMuted,
            EchoSuppressionEnabled = true,
            TtsFeedbackEnabled = SpeakReplies,
            Language = "auto",
            MicMuted = MicMuted,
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
