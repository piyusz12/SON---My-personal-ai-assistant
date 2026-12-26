// SON.Desktop/ViewModels/MiniCompanionViewModel.cs — ViewModel for Floating Mini AI Companion
//
// Architectural role in SON.Desktop:
//   - Drives the compact MiniCompanionWindow overlay when MainWindow is minimized into companion mode.
//   - Supports quick chat prompt submission (`SendChatAsync`), one-click screen capture + vision analysis
//     (`SnapAndAnalyzeScreenAsync`), local WASAPI voice capture (`ToggleVoiceAsync`), and window restore/minimize events.
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media.Imaging;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// ViewModel for the floating mini companion overlay providing quick chat, screen analysis, and voice turns.
    /// </summary>
    public partial class MiniCompanionViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly IScreenCaptureService _screenCaptureService;

        [ObservableProperty]
        private string promptText = string.Empty;

        [ObservableProperty]
        private string lastSubmittedPrompt = string.Empty;

        [ObservableProperty]
        private bool hasPrompt = false;

        [ObservableProperty]
        private string latestResponse = string.Empty;

        [ObservableProperty]
        private string statusText = "SON AI • Ready to assist";

        [ObservableProperty]
        private bool isBusy = false;

        [ObservableProperty]
        private bool isRecording = false;

        [ObservableProperty]
        private bool hasResponse = false;

        [ObservableProperty]
        private bool isCompactGlassMode = false;

        [ObservableProperty]
        private bool autoSpeakReplies = true;

        [ObservableProperty]
        private string activeModel = "qwen3.5:4b";

        public event Action? RequestRestoreMainWindow;
        public event Action? RequestMinimizeToTaskbar;
        public event Action? RequestCloseMini;

        public MiniCompanionViewModel(IIpcClient ipcClient, IScreenCaptureService screenCaptureService)
        {
            _ipcClient = ipcClient;
            _screenCaptureService = screenCaptureService;
            if (!string.IsNullOrEmpty(_ipcClient.ActiveModel))
            {
                ActiveModel = _ipcClient.ActiveModel;
            }
            _ipcClient.ConnectionChanged += (_, connected) =>
            {
                if (connected && !string.IsNullOrEmpty(_ipcClient.ActiveModel))
                {
                    UiThread.Run(() => ActiveModel = _ipcClient.ActiveModel);
                }
            };
        }

        /// <summary>Submits the mini overlay prompt to <c>chat_send</c>, connecting IPC on demand if needed.</summary>
        [RelayCommand]
        public async Task SubmitPromptAsync()
        {
            if (string.IsNullOrWhiteSpace(PromptText) || IsBusy) return;

            string query = PromptText.Trim();
            LastSubmittedPrompt = query;
            HasPrompt = true;
            PromptText = string.Empty;
            IsBusy = true;
            StatusText = "Thinking with local model...";

            try
            {
                if (!_ipcClient.IsConnected && await _ipcClient.ConnectAsync())
                {
                    await _ipcClient.HandshakeAsync();
                }
                if (!string.IsNullOrEmpty(_ipcClient.ActiveModel))
                {
                    ActiveModel = _ipcClient.ActiveModel;
                }

                var resp = await _ipcClient.SendChatAsync(query);
                if (resp != null && !string.IsNullOrEmpty(resp.Response))
                {
                    LatestResponse = resp.Response.Trim();
                    HasResponse = true;
                    IsCompactGlassMode = false;
                    StatusText = "Response ready • SON AI";
                    if (AutoSpeakReplies)
                    {
                        _ = _ipcClient.VoiceSpeakWithOptionsAsync(LatestResponse, "auto", null);
                    }
                }
                else if (resp != null && !string.IsNullOrEmpty(resp.Error))
                {
                    LatestResponse = $"Notice: {resp.Error}";
                    HasResponse = true;
                    StatusText = "Completed with warning";
                }
                else
                {
                    LatestResponse = "Backend Offline: Could not reach SON Rust orchestrator. Click Reconnect or ensure son-backend.exe is running.";
                    HasResponse = true;
                    StatusText = "Backend disconnected";
                }
            }
            catch (Exception ex)
            {
                LatestResponse = $"Offline: {ex.Message}";
                HasResponse = true;
                StatusText = "Error connecting";
            }
            finally
            {
                IsBusy = false;
            }
        }

        /// <summary>Dispatches quick-action buttons (SnapScreen, FixError, Summarize, Explain).</summary>
        [RelayCommand]
        public async Task ExecuteQuickActionAsync(string? actionType)
        {
            if (IsBusy) return;

            switch (actionType)
            {
                case "SnapScreen":
                    await SnapAndAnalyzeScreenAsync("Analyze what is currently open on my screen and summarize key information.");
                    break;
                case "FixError":
                    await SnapAndAnalyzeScreenAsync("Find any errors, build failures, or stack traces on screen and give a fix.");
                    break;
                case "Summarize":
                    PromptText = "Summarize the active context and highlight action items.";
                    await SubmitPromptAsync();
                    break;
                case "Explain":
                    PromptText = "Explain the concepts on screen simply and concisely.";
                    await SubmitPromptAsync();
                    break;
                default:
                    break;
            }
        }

        /// <summary>Captures the primary display via GDI and analyzes it with <c>vision_analyze</c> in HUD mode.</summary>
        [RelayCommand]
        public async Task SnapAndAnalyzeScreenAsync(string? customPrompt = null)
        {
            if (IsBusy) return;

            IsBusy = true;
            StatusText = "Capturing screen display...";

            try
            {
                // 1. Capture primary display using GDI
                string savedPath = CaptureAndSaveDisplay();

                StatusText = "Analyzing screen context with vision AI...";
                if (!_ipcClient.IsConnected && await _ipcClient.ConnectAsync())
                {
                    await _ipcClient.HandshakeAsync();
                }
                if (!string.IsNullOrEmpty(_ipcClient.ActiveModel))
                {
                    ActiveModel = _ipcClient.ActiveModel;
                }

                string prompt = customPrompt ?? "Analyze this screen screenshot and provide a concise summary of what is visible.";
                LastSubmittedPrompt = prompt;
                HasPrompt = true;
                var visionResp = await _ipcClient.AnalyzeVisionAsync(savedPath, prompt, "hud");

                if (!string.IsNullOrEmpty(visionResp))
                {
                    LatestResponse = visionResp.Trim();
                    HasResponse = true;
                    StatusText = "Screen analysis complete";
                }
                else
                {
                    LatestResponse = "Backend Offline: Screenshot saved locally, but SON Rust vision service is disconnected.";
                    HasResponse = true;
                    StatusText = "Backend disconnected";
                }
            }
            catch (Exception ex)
            {
                LatestResponse = $"Screen capture error: {ex.Message}";
                HasResponse = true;
                StatusText = "Capture failed";
            }
            finally
            {
                IsBusy = false;
            }
        }

        private string CaptureAndSaveDisplay()
        {
            return _screenCaptureService.CaptureAndSaveDisplay();
        }

        /// <summary>Toggles local WASAPI microphone capture and auto-chat voice response.</summary>
        [RelayCommand(AllowConcurrentExecutions = true)]
        public async Task ToggleVoiceAsync()
        {
            if (IsRecording)
            {
                await _ipcClient.VoiceStopAsync();
                IsRecording = false;
                StatusText = "Voice capture stopped";
                return;
            }

            if (!_ipcClient.IsConnected && !await _ipcClient.ConnectAsync())
            {
                LatestResponse = "Voice Unavailable: Connect SON Rust backend first.";
                HasResponse = true;
                StatusText = "Backend disconnected";
                return;
            }

            IsRecording = true;
            StatusText = "Listening on WASAPI microphone...";
            try
            {
                var caps = await _ipcClient.GetSttCapabilitiesAsync();
                string sttLang = caps?.Capabilities.HindiHinglishOfflineAvailable == true ? "auto" : "en-IN";
                var outcome = await _ipcClient.VoiceListenAdvancedAsync(
                    8,
                    sttLang,
                    null,
                    null,
                    speakResponse: AutoSpeakReplies,
                    agentMode: "task");
                if (!string.IsNullOrWhiteSpace(outcome.Transcript))
                {
                    LastSubmittedPrompt = outcome.Transcript;
                    HasPrompt = true;
                }
                if (outcome.Success && !string.IsNullOrWhiteSpace(outcome.Response))
                {
                    LatestResponse = outcome.Response;
                    HasResponse = true;
                    IsCompactGlassMode = false;
                    StatusText = string.IsNullOrWhiteSpace(outcome.SpokenBackend)
                        ? "Voice turn complete"
                        : $"Spoken via {outcome.SpokenBackend}";
                }
                else
                {
                    StatusText = outcome.Success ? "No speech detected" : "Voice capture failed";
                }
            }
            finally
            {
                IsRecording = false;
            }
        }

        [RelayCommand]
        public void ToggleCompactGlassMode()
        {
            IsCompactGlassMode = !IsCompactGlassMode;
        }

        [RelayCommand]
        public void ToggleAutoSpeak()
        {
            AutoSpeakReplies = !AutoSpeakReplies;
        }

        [RelayCommand]
        public void ClearResponse()
        {
            LatestResponse = string.Empty;
            HasResponse = false;
            HasPrompt = false;
            StatusText = "SON AI • Ready to assist";
        }

        [RelayCommand]
        public void CopyPrompt()
        {
            string textToCopy = !string.IsNullOrWhiteSpace(PromptText) ? PromptText : LastSubmittedPrompt;
            if (!string.IsNullOrWhiteSpace(textToCopy))
            {
                try
                {
                    Clipboard.SetText(textToCopy);
                    StatusText = "Prompt copied to clipboard!";
                }
                catch (Exception) { }
            }
        }

        [RelayCommand]
        public void CopyResponse()
        {
            if (!string.IsNullOrEmpty(LatestResponse))
            {
                try
                {
                    Clipboard.SetText(LatestResponse);
                    StatusText = "Response copied to clipboard!";
                }
                catch { }
            }
        }

        [RelayCommand]
        public void MinimizeToTaskbar()
        {
            RequestMinimizeToTaskbar?.Invoke();
        }

        [RelayCommand]
        public void RestoreMainWindow()
        {
            RequestRestoreMainWindow?.Invoke();
        }

        [RelayCommand]
        public void CloseMini()
        {
            RequestCloseMini?.Invoke();
        }
    }
}
