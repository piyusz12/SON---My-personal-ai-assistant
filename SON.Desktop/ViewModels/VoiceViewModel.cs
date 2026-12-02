// SON.Desktop/ViewModels/VoiceViewModel.cs — Voice Interface ViewModel
using System;
using System.Threading;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public partial class VoiceViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private CancellationTokenSource? _listenCts;

        [ObservableProperty]
        private bool isRecording = false;

        [ObservableProperty]
        private string voiceStatus = "Standby — Microphone ready";

        [ObservableProperty]
        private string selectedAudioDevice = "Default System Microphone (WASAPI)";

        [ObservableProperty]
        private string selectedTtsEngine = "Piper ONNX (Neural Local) + SAPI Fallback";

        [ObservableProperty]
        private string selectedSttEngine = "Offline Windows Speech / Whisper";

        [ObservableProperty]
        private string backendStatus = "Offline";

        public VoiceViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
            _ipcClient.ConnectionChanged += (s, connected) =>
            {
                BackendStatus = connected ? "Online (Native Rust Voice Ready)" : "Offline (Backend disconnected)";
            };
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            BackendStatus = _ipcClient.IsConnected ? "Online (Native Rust Voice Ready)" : "Offline (Backend disconnected)";
        }

        [RelayCommand(AllowConcurrentExecutions = true)]
        private async Task ToggleRecordingAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                VoiceStatus = "Cannot record: Native Rust backend is offline.";
                IsRecording = false;
                return;
            }

            if (IsRecording)
            {
                IsRecording = false;
                _listenCts?.Cancel();
                await _ipcClient.VoiceStopAsync();
                VoiceStatus = "Stopped listening / playback cancelled.";
                return;
            }

            IsRecording = true;
            VoiceStatus = "Listening via WASAPI microphone...";
            _listenCts = new CancellationTokenSource();

            try
            {
                var outcome = await _ipcClient.VoiceListenAsync(8, _listenCts.Token);
                if (outcome.Success)
                {
                    VoiceStatus = string.IsNullOrWhiteSpace(outcome.Transcript)
                        ? "No speech recognized — try speaking clearly closer to mic."
                        : $"Heard: \"{outcome.Transcript}\" → {(string.IsNullOrWhiteSpace(outcome.Response) ? "Processed" : outcome.Response)}";
                }
                else
                {
                    VoiceStatus = $"Voice capture notice: {outcome.Response}";
                }
            }
            catch (OperationCanceledException)
            {
                VoiceStatus = "Voice capture cancelled.";
            }
            catch (Exception ex)
            {
                VoiceStatus = $"Voice error: {ex.Message}";
            }
            finally
            {
                IsRecording = false;
            }
        }
    }
}
