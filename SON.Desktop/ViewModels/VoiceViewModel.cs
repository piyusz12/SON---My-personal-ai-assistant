// SON.Desktop/ViewModels/VoiceViewModel.cs — Local WASAPI Speech & Honest Multilingual Voice ViewModel
//
// Architectural role in SON.Desktop:
//   - Manages local WASAPI microphone capture (`voice_listen` / `voice_stop`), local TTS playback (`voice_speak`),
//     and audio device discovery (`voice_devices`, `stt_capabilities`).
//   - Enforces honest capability reporting: if Hindi/Hinglish Whisper GGML weights are not provisioned,
//     surfaces the missing-model notice instead of silently falling back to English STT.
using System;
using System.Collections.ObjectModel;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// ViewModel for local speech recognition, neural/SAPI voice synthesis, and audio device selection.
    /// </summary>
    public partial class VoiceViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private CancellationTokenSource? _listenCts;

        [ObservableProperty]
        private bool isRecording = false;

        [ObservableProperty]
        private bool isSpeaking = false;

        [ObservableProperty]
        private string voiceStateLabel = "Idle"; // Idle, Listening, Processing, Speaking, Cancelled, Unavailable

        [ObservableProperty]
        private string voiceStatus = "Standby — Microphone ready";

        [ObservableProperty]
        private string recognizedTranscript = string.Empty;

        [ObservableProperty]
        private string assistantVoiceResponse = string.Empty;

        [ObservableProperty]
        private AudioDeviceDto? selectedInputDevice;

        [ObservableProperty]
        private AudioDeviceDto? selectedOutputDevice;

        [ObservableProperty]
        private string selectedAudioDevice = "Default System Microphone (WASAPI)";

        [ObservableProperty]
        private string selectedLanguage = "English (Offline)";

        [ObservableProperty]
        private bool isContinuousConversation = false;

        [ObservableProperty]
        private bool autoSpeakReplies = true;

        [ObservableProperty]
        private int conversationTurnsCount = 0;

        [ObservableProperty]
        private string selectedTtsEngine = "Checking...";

        [ObservableProperty]
        private string selectedSttEngine = "Checking...";

        [ObservableProperty]
        private bool englishAvailable = true;

        [ObservableProperty]
        private bool hindiHinglishAvailable = false;

        [ObservableProperty]
        private string languageAvailabilityNote = "Checking offline speech model availability...";

        [ObservableProperty]
        private string backendStatus = "Offline";

        public ObservableCollection<AudioDeviceDto> InputDevices { get; } = new();
        public ObservableCollection<AudioDeviceDto> OutputDevices { get; } = new();
        public ObservableCollection<string> LanguageChoices { get; } = new()
        {
            "English (Offline)",
            "English (India / Hinglish Reply)",
            "Hindi / Hinglish (Whisper GGML)"
        };

        private CancellationTokenSource? _talkLoopCts;

        private string ResolveSttLanguageCode()
        {
            if (SelectedLanguage.Contains("Whisper", StringComparison.OrdinalIgnoreCase)
                || SelectedLanguage.StartsWith("Hindi", StringComparison.OrdinalIgnoreCase))
            {
                return HindiHinglishAvailable ? "auto" : "hi";
            }
            if (SelectedLanguage.Contains("India", StringComparison.OrdinalIgnoreCase))
            {
                return "en-IN";
            }
            return "en-US";
        }

        private string ResolveTtsLanguageCode()
        {
            if (SelectedLanguage.Contains("India", StringComparison.OrdinalIgnoreCase)
                || SelectedLanguage.Contains("Hinglish", StringComparison.OrdinalIgnoreCase))
            {
                return "hinglish";
            }
            return "auto";
        }

        public bool IsAudioActive => IsRecording || IsSpeaking;

        public VoiceViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
            _ipcClient.ConnectionChanged += (_, connected) =>
            {
                RunOnUi(() =>
                {
                    BackendStatus = connected ? "Online" : "Offline";
                    if (connected)
                    {
                        _ = RefreshCapabilitiesAndDevicesAsync();
                    }
                    else
                    {
                        VoiceStateLabel = "Unavailable";
                        SelectedTtsEngine = "Unavailable (Backend offline)";
                        SelectedSttEngine = "Unavailable (Backend offline)";
                    }
                });
            };
        }

        partial void OnIsRecordingChanged(bool value) => OnPropertyChanged(nameof(IsAudioActive));
        partial void OnIsSpeakingChanged(bool value) => OnPropertyChanged(nameof(IsAudioActive));

        partial void OnSelectedLanguageChanged(string value)
        {
            UpdateLanguageHonestyNotice();
        }

        partial void OnSelectedInputDeviceChanged(AudioDeviceDto? value)
        {
            if (value != null)
            {
                SelectedAudioDevice = value.DisplayLabel;
            }
        }

        /// <summary>Discovers audio input/output devices and installed STT/TTS engines on navigation.</summary>
        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            BackendStatus = _ipcClient.IsConnected ? "Online" : "Offline";
            if (_ipcClient.IsConnected)
            {
                _ = RefreshCapabilitiesAndDevicesAsync();
            }
            else
            {
                VoiceStateLabel = "Unavailable";
                LanguageAvailabilityNote = "Connect SON Rust backend to inspect installed STT/TTS engines and audio devices.";
            }
        }

        /// <summary>Queries <c>voice_devices</c> and <c>stt_capabilities</c> to update device lists and engine readiness.</summary>
        [RelayCommand]
        public async Task RefreshCapabilitiesAndDevicesAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                BackendStatus = "Offline";
                VoiceStateLabel = "Unavailable";
                return;
            }

            var devResp = await _ipcClient.GetVoiceDevicesAsync();
            var sttResp = await _ipcClient.GetSttCapabilitiesAsync();

            RunOnUi(() =>
            {
                BackendStatus = "Online";
                if (devResp != null)
                {
                    InputDevices.Clear();
                    OutputDevices.Clear();
                    foreach (var d in devResp.Devices)
                    {
                        if (d.IsInput) InputDevices.Add(d);
                        if (d.IsOutput) OutputDevices.Add(d);
                    }
                    SelectedInputDevice = InputDevices.FirstOrDefault(d => d.IsDefault) ?? InputDevices.FirstOrDefault();
                    SelectedOutputDevice = OutputDevices.FirstOrDefault(d => d.IsDefault) ?? OutputDevices.FirstOrDefault();

                    SelectedTtsEngine = devResp.PiperAvailable
                        ? "Piper ONNX (Neural Local) + SAPI Fallback"
                        : "Windows SAPI5 Local Voices (Piper ONNX not provisioned)";
                }

                if (sttResp != null)
                {
                    EnglishAvailable = sttResp.Capabilities.EnglishOfflineAvailable;
                    HindiHinglishAvailable = sttResp.Capabilities.HindiHinglishOfflineAvailable;
                    var backend = sttResp.Capabilities.ActiveMultilingualBackend;
                    var fwModel = sttResp.Capabilities.FasterWhisperModel;
                    var micSuffix = sttResp.Capabilities.MicrophoneDevicesCount > 0
                        ? $" · {sttResp.Capabilities.MicrophoneDevicesCount} mic(s)"
                        : " · no mic detected";
                    SelectedSttEngine = HindiHinglishAvailable
                        ? backend == "faster_whisper_python"
                            ? $"faster-whisper ({fwModel ?? "local"}) + Windows System.Speech{micSuffix}"
                            : $"Whisper CLI Multilingual + Windows System.Speech (EN){micSuffix}"
                        : $"Windows System.Speech (EN-US / EN-IN){micSuffix}";
                }

                VoiceStateLabel = IsRecording ? "Listening" : (IsSpeaking ? "Speaking" : "Idle");
                UpdateLanguageHonestyNotice(sttResp?.Capabilities);
            });
        }

        /// <summary>Updates the UI availability notice so unprovisioned offline language packs are clearly disclosed.</summary>
        private void UpdateLanguageHonestyNotice(SttCapabilityReportDto? cap = null)
        {
            if (SelectedLanguage.Contains("Hindi", StringComparison.OrdinalIgnoreCase))
            {
                if (HindiHinglishAvailable)
                {
                    if (cap?.ActiveMultilingualBackend == "faster_whisper_python")
                    {
                        var models = cap.FasterWhisperAvailableModels.Count > 0
                            ? string.Join(", ", cap.FasterWhisperAvailableModels)
                            : (cap.FasterWhisperModel ?? "local");
                        LanguageAvailabilityNote =
                            $"Hindi/Hinglish ready offline via faster-whisper ({cap.FasterWhisperModel ?? "local"}; cached: {models}).";
                    }
                    else
                    {
                        LanguageAvailabilityNote = "Hindi/Hinglish Whisper GGML model is installed and ready for offline transcription.";
                    }
                }
                else
                {
                    var guide = cap?.ProvisioningGuide;
                    LanguageAvailabilityNote = string.IsNullOrWhiteSpace(guide)
                        ? "Hindi/Hinglish Whisper GGML model is NOT installed. SON will NOT silently substitute English."
                        : $"Unavailable: Hindi/Hinglish model missing. {guide}";
                }
            }
            else
            {
                LanguageAvailabilityNote = EnglishAvailable
                    ? "English offline STT & TTS ready locally."
                    : "English offline STT engine unavailable.";
            }
        }

        /// <summary>Starts or cancels a local WASAPI voice capture and auto-chat turn.</summary>
        [RelayCommand(AllowConcurrentExecutions = true)]
        private async Task ToggleRecordingAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                VoiceStatus = "Cannot record: SON Rust backend is offline.";
                VoiceStateLabel = "Unavailable";
                IsRecording = false;
                return;
            }

            if (IsRecording)
            {
                IsRecording = false;
                _listenCts?.Cancel();
                await _ipcClient.VoiceStopAsync();
                VoiceStateLabel = "Cancelled";
                VoiceStatus = "Listening stopped cleanly.";
                return;
            }

            if ((SelectedLanguage.Contains("Whisper", StringComparison.OrdinalIgnoreCase)
                    || SelectedLanguage.StartsWith("Hindi", StringComparison.OrdinalIgnoreCase))
                && !HindiHinglishAvailable)
            {
                VoiceStateLabel = "Model Missing";
                VoiceStatus = "Hindi/Hinglish Whisper model is not provisioned on this machine. Select English or provision GGML weights.";
                return;
            }

            string sttLang = ResolveSttLanguageCode();
            string? inDev = SelectedInputDevice?.Name;
            string? outDev = SelectedOutputDevice?.Name;

            IsRecording = true;
            VoiceStateLabel = "Listening";
            VoiceStatus = $"Listening via {SelectedAudioDevice} ({sttLang})...";
            _listenCts?.Dispose();
            _listenCts = new CancellationTokenSource();

            try
            {
                var outcome = await _ipcClient.VoiceListenAdvancedAsync(
                    8,
                    sttLang,
                    inDev,
                    outDev,
                    speakResponse: AutoSpeakReplies,
                    agentMode: "task",
                    cancellationToken: _listenCts.Token);
                if (outcome.Success)
                {
                    RecognizedTranscript = outcome.Transcript;
                    AssistantVoiceResponse = outcome.Response;
                    VoiceStateLabel = string.IsNullOrWhiteSpace(outcome.Transcript) ? "Idle" : "Completed";
                    VoiceStatus = string.IsNullOrWhiteSpace(outcome.Transcript)
                        ? "No speech recognized — speak closer to your microphone."
                        : string.IsNullOrWhiteSpace(outcome.FallbackWarning)
                            ? $"Heard: \"{outcome.Transcript}\""
                            : $"Heard: \"{outcome.Transcript}\" ({outcome.FallbackWarning})";
                }
                else
                {
                    VoiceStateLabel = "Error";
                    VoiceStatus = $"Voice notice: {outcome.Response}";
                }
            }
            catch (OperationCanceledException)
            {
                VoiceStateLabel = "Cancelled";
                VoiceStatus = "Voice capture cancelled.";
            }
            catch (Exception ex)
            {
                VoiceStateLabel = "Error";
                VoiceStatus = $"Voice error: {ex.Message}";
            }
            finally
            {
                IsRecording = false;
            }
        }

        /// <summary>Starts or stops hands-free continuous "Talk With Me" conversation loop.</summary>
        [RelayCommand(AllowConcurrentExecutions = true)]
        public async Task ToggleContinuousTalkAsync()
        {
            if (IsContinuousConversation)
            {
                IsContinuousConversation = false;
                _talkLoopCts?.Cancel();
                _listenCts?.Cancel();
                if (_ipcClient.IsConnected)
                {
                    await _ipcClient.VoiceStopAsync();
                }
                IsRecording = false;
                IsSpeaking = false;
                VoiceStateLabel = "Idle";
                VoiceStatus = "Hands-free conversation paused.";
                return;
            }

            if (!_ipcClient.IsConnected && !await _ipcClient.ConnectAsync())
            {
                VoiceStateLabel = "Unavailable";
                VoiceStatus = "Cannot start Talk With Me: SON Rust backend is offline.";
                return;
            }

            if ((SelectedLanguage.Contains("Whisper", StringComparison.OrdinalIgnoreCase)
                    || SelectedLanguage.StartsWith("Hindi", StringComparison.OrdinalIgnoreCase))
                && !HindiHinglishAvailable)
            {
                VoiceStateLabel = "Model Missing";
                VoiceStatus = "Hindi/Hinglish Whisper model is not provisioned on this machine. Select 'English (India / Hinglish Reply)' or install Whisper GGML.";
                return;
            }

            _talkLoopCts?.Cancel();
            _talkLoopCts?.Dispose();
            _talkLoopCts = new CancellationTokenSource();
            var loopToken = _talkLoopCts.Token;

            IsContinuousConversation = true;
            VoiceStatus = "Talk With Me active — speak naturally in English or Hinglish anytime...";

            try
            {
                while (!loopToken.IsCancellationRequested && IsContinuousConversation)
                {
                    string sttLang = ResolveSttLanguageCode();
                    string? inDev = SelectedInputDevice?.Name;
                    string? outDev = SelectedOutputDevice?.Name;

                    IsRecording = true;
                    VoiceStateLabel = "Listening";
                    VoiceStatus = $"Talk With Me listening ({sttLang})...";

                    var outcome = await _ipcClient.VoiceListenAdvancedAsync(
                        8,
                        sttLang,
                        inDev,
                        outDev,
                        speakResponse: AutoSpeakReplies,
                        agentMode: "task",
                        cancellationToken: loopToken);

                    IsRecording = false;
                    if (loopToken.IsCancellationRequested || !IsContinuousConversation) break;

                    if (outcome.Success && !string.IsNullOrWhiteSpace(outcome.Transcript))
                    {
                        RecognizedTranscript = outcome.Transcript;
                        AssistantVoiceResponse = outcome.Response;
                        ConversationTurnsCount++;
                        VoiceStateLabel = "Ready";
                        VoiceStatus = string.IsNullOrWhiteSpace(outcome.FallbackWarning)
                            ? $"Turn {ConversationTurnsCount}: \"{outcome.Transcript}\""
                            : $"Turn {ConversationTurnsCount}: {outcome.FallbackWarning}";
                        await Task.Delay(350, loopToken);
                    }
                    else if (outcome.Success)
                    {
                        VoiceStatus = "Talk With Me ready — waiting for speech...";
                        await Task.Delay(300, loopToken);
                    }
                    else
                    {
                        VoiceStateLabel = "Error";
                        VoiceStatus = string.IsNullOrWhiteSpace(outcome.Response)
                            ? "Hands-free capture stopped due to audio error."
                            : outcome.Response;
                        break;
                    }
                }
            }
            catch (OperationCanceledException)
            {
                VoiceStateLabel = "Idle";
            }
            finally
            {
                IsContinuousConversation = false;
                IsRecording = false;
                IsSpeaking = false;
            }
        }

        /// <summary>Executes and optionally speaks a quick sample text instruction cleanly.</summary>
        [RelayCommand]
        public async Task RunQuickVoicePromptAsync(string? commandText)
        {
            if (string.IsNullOrWhiteSpace(commandText) || !_ipcClient.IsConnected) return;
            RecognizedTranscript = commandText;
            VoiceStateLabel = "Processing";
            VoiceStatus = $"Running \"{commandText}\"...";
            var res = await _ipcClient.SendChatV5Async(commandText, null, "task", null, null, false);
            if (res != null)
            {
                AssistantVoiceResponse = string.IsNullOrWhiteSpace(res.Response)
                    ? (res.Error ?? "Done.")
                    : res.Response;
                VoiceStateLabel = "Completed";
                if (AutoSpeakReplies && !string.IsNullOrWhiteSpace(AssistantVoiceResponse))
                {
                    await SpeakLastResponseAsync();
                }
            }
        }

        /// <summary>Speaks the latest assistant voice response (or a readiness test phrase) via local TTS.</summary>
        [RelayCommand]
        public async Task SpeakLastResponseAsync()
        {
            if (!_ipcClient.IsConnected) return;
            string toSpeak = string.IsNullOrWhiteSpace(AssistantVoiceResponse)
                ? "SON local voice playback check ready."
                : AssistantVoiceResponse;

            IsSpeaking = true;
            VoiceStateLabel = "Speaking";
            VoiceStatus = "Speaking locally...";
            try
            {
                var (ok, backend, interrupted, warning) = await _ipcClient.VoiceSpeakWithOptionsAsync(
                    toSpeak,
                    ResolveTtsLanguageCode(),
                    SelectedOutputDevice?.Name);
                VoiceStateLabel = interrupted ? "Cancelled" : (ok ? "Idle" : "Error");
                VoiceStatus = ok
                    ? (string.IsNullOrWhiteSpace(warning) ? $"Playback complete ({backend})." : $"Playback ({backend}): {warning}")
                    : $"Playback failed ({backend}).";
            }
            finally
            {
                IsSpeaking = false;
            }
        }

        /// <summary>Cancels any active voice capture and stops backend TTS playback.</summary>
        [RelayCommand]
        public async Task StopSpeakingAsync()
        {
            IsContinuousConversation = false;
            _talkLoopCts?.Cancel();
            _listenCts?.Cancel();
            if (_ipcClient.IsConnected)
            {
                await _ipcClient.VoiceStopAsync();
            }
            IsRecording = false;
            IsSpeaking = false;
            VoiceStateLabel = "Cancelled";
            VoiceStatus = "Audio playback & listening stopped.";
        }

        public override void OnNavigatedFrom()
        {
            IsContinuousConversation = false;
            _talkLoopCts?.Cancel();
            _listenCts?.Cancel();
        }

        [RelayCommand]
        public void ToggleAutoSpeak() => AutoSpeakReplies = !AutoSpeakReplies;

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
