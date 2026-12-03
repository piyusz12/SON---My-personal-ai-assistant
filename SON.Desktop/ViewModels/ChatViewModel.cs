// SON.Desktop/ViewModels/ChatViewModel.cs — Multi-Conversation Local AI Chat Workspace ViewModel
using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public partial class ChatViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly IBackendProcessManager? _backendProcessManager;
        private readonly IConfirmationService? _confirmationService;
        private readonly string _historyPath;
        private CancellationTokenSource? _sendCts;

        [ObservableProperty]
        private string inputText = string.Empty;

        [ObservableProperty]
        private bool isSending = false;

        [ObservableProperty]
        private bool isConnected = false;

        [ObservableProperty]
        private string? errorMessage;

        [ObservableProperty]
        private string assistantActivityText = "Ready";

        [ObservableProperty]
        private string selectedModel = "llama3.2:latest";

        [ObservableProperty]
        private string conversationSearchQuery = string.Empty;

        [ObservableProperty]
        private ConversationThread? activeConversation;

        [ObservableProperty]
        private bool isRenamingActive = false;

        [ObservableProperty]
        private string renameTitleInput = string.Empty;

        [ObservableProperty]
        private bool showStarterDeck = true;

        public ObservableCollection<ConversationThread> Conversations { get; } = new();
        public ObservableCollection<ConversationThread> FilteredConversations { get; } = new();
        public ObservableCollection<string> AvailableModels { get; } = new();
        public ObservableCollection<ChatMessage> Messages { get; } = new();

        public ChatViewModel(
            IIpcClient ipcClient,
            IBackendProcessManager? backendProcessManager = null,
            IConfirmationService? confirmationService = null,
            string? historyPath = null)
        {
            _ipcClient = ipcClient;
            _backendProcessManager = backendProcessManager;
            _confirmationService = confirmationService;
            _historyPath = historyPath ?? Path.Combine(SonPaths.DataDirectory, "conversations.json");

            _ipcClient.ConnectionChanged += (_, connected) =>
            {
                IsConnected = connected;
                ErrorMessage = connected
                    ? null
                    : "Backend disconnected. Check that the SON Rust backend is running.";
                AssistantActivityText = connected ? "Ready" : "Backend Offline";
            };

            LoadConversations();
            Messages.CollectionChanged += (_, _) => RefreshStarterDeckVisibility();
            RefreshStarterDeckVisibility();
            if (!string.IsNullOrWhiteSpace(_ipcClient.ActiveModel))
            {
                SelectedModel = _ipcClient.ActiveModel;
            }
        }

        private void RefreshStarterDeckVisibility()
        {
            ShowStarterDeck = !Messages.Any(m => m.IsUser);
        }

        private void LoadConversations()
        {
            Conversations.Clear();
            try
            {
                if (File.Exists(_historyPath))
                {
                    var loaded = JsonSerializer.Deserialize<List<ConversationThread>>(File.ReadAllText(_historyPath));
                    if (loaded != null && loaded.Count > 0)
                    {
                        foreach (var c in loaded)
                        {
                            // Ensure segments parsed on deserialize
                            foreach (var m in c.Messages)
                            {
                                _ = ChatMessage.ParseContentSegments(m.Text);
                                m.Text = m.Text;
                            }
                            Conversations.Add(c);
                        }
                    }
                }
            }
            catch { }

            if (Conversations.Count == 0)
            {
                Conversations.Add(CreateDefaultConversation("conv_desktop", "Main Session"));
            }

            SelectConversation(Conversations[0]);
            ApplyConversationFilter();
        }

        private static ConversationThread CreateDefaultConversation(string? id = null, string? title = null)
        {
            var thread = new ConversationThread
            {
                ConversationId = id ?? $"conv_{Guid.NewGuid():N}"[..16],
                Title = title ?? $"Chat {DateTime.Now:HH:mm}",
                UpdatedAt = DateTime.Now,
                LastPreview = "Ready to assist locally"
            };
            thread.Messages.Add(new ChatMessage
            {
                Sender = "SON",
                IsUser = false,
                ActivityPhase = "Completed",
                Text = "Hello! I am SON, running locally on your machine. Ask a question, inspect files/code, or request a workflow.",
                Timestamp = DateTime.Now,
            });
            return thread;
        }

        private void SaveConversations()
        {
            try
            {
                string? dir = Path.GetDirectoryName(_historyPath);
                if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);

                // Keep a clean copy synchronized with Messages
                var snapshot = Conversations.Take(40).ToList();
                File.WriteAllText(_historyPath, JsonSerializer.Serialize(snapshot, new JsonSerializerOptions { WriteIndented = true }));
            }
            catch { }
        }

        partial void OnConversationSearchQueryChanged(string value) => ApplyConversationFilter();

        private void ApplyConversationFilter()
        {
            FilteredConversations.Clear();
            IEnumerable<ConversationThread> matches = string.IsNullOrWhiteSpace(ConversationSearchQuery)
                ? Conversations
                : Conversations.Where(c =>
                    c.Title.Contains(ConversationSearchQuery, StringComparison.OrdinalIgnoreCase) ||
                    c.LastPreview.Contains(ConversationSearchQuery, StringComparison.OrdinalIgnoreCase));

            foreach (var item in matches)
            {
                FilteredConversations.Add(item);
            }
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            IsConnected = _ipcClient.IsConnected;
            if (!string.IsNullOrEmpty(_ipcClient.ActiveModel))
            {
                SelectedModel = _ipcClient.ActiveModel;
            }
            if (_ipcClient.IsConnected)
            {
                _ = RefreshModelsAsync();
            }
        }

        [RelayCommand]
        public async Task RefreshModelsAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var res = await _ipcClient.ListModelsAsync();
            if (res == null) return;

            AvailableModels.Clear();
            foreach (var m in res.Models) AvailableModels.Add(m);
            if (!string.IsNullOrWhiteSpace(res.ActiveModel))
            {
                SelectedModel = res.ActiveModel;
            }
        }

        partial void OnSelectedModelChanged(string value)
        {
            if (string.IsNullOrWhiteSpace(value)) return;
            if (_ipcClient.IsConnected && !string.Equals(_ipcClient.ActiveModel, value, StringComparison.Ordinal))
            {
                _ = _ipcClient.SetActiveModelAsync(value);
            }
        }

        [RelayCommand]
        public void NewConversation()
        {
            var thread = CreateDefaultConversation();
            thread.Model = SelectedModel;
            Conversations.Insert(0, thread);
            SelectConversation(thread);
            ApplyConversationFilter();
            SaveConversations();
        }

        [RelayCommand]
        public void SelectConversation(ConversationThread? thread)
        {
            if (thread == null) return;
            ActiveConversation = thread;
            Messages.Clear();
            foreach (var m in thread.Messages)
            {
                Messages.Add(m);
            }
        }

        [RelayCommand]
        public void BeginRenameConversation()
        {
            if (ActiveConversation == null) return;
            RenameTitleInput = ActiveConversation.Title;
            IsRenamingActive = true;
        }

        [RelayCommand]
        public void CommitRenameConversation()
        {
            if (ActiveConversation != null && !string.IsNullOrWhiteSpace(RenameTitleInput))
            {
                ActiveConversation.Title = RenameTitleInput.Trim();
                SaveConversations();
            }
            IsRenamingActive = false;
        }

        [RelayCommand]
        public async Task DeleteConversationAsync(ConversationThread? thread)
        {
            var target = thread ?? ActiveConversation;
            if (target == null) return;

            if (_confirmationService != null)
            {
                bool ok = await _confirmationService.ConfirmAsync(
                    "Delete Conversation",
                    $"Delete conversation '{target.Title}' from local history? This cannot be undone.",
                    "Delete",
                    isDanger: true);
                if (!ok) return;
            }

            Conversations.Remove(target);
            if (Conversations.Count == 0)
            {
                Conversations.Add(CreateDefaultConversation());
            }
            SelectConversation(Conversations[0]);
            ApplyConversationFilter();
            SaveConversations();
        }

        [RelayCommand]
        public async Task UseStarterPromptAsync(string prompt)
        {
            if (string.IsNullOrWhiteSpace(prompt) || IsSending) return;
            InputText = prompt;
            await SendMessageAsync();
        }

        [RelayCommand]
        private async Task SendMessageAsync()
        {
            if (string.IsNullOrWhiteSpace(InputText) || IsSending) return;

            ActiveConversation ??= Conversations.FirstOrDefault() ?? CreateDefaultConversation("conv_desktop", "Main Session");

            string prompt = InputText.Trim();
            InputText = string.Empty;
            ErrorMessage = null;

            var userMsg = new ChatMessage
            {
                Sender = "You",
                IsUser = true,
                Text = prompt,
                Timestamp = DateTime.Now,
            };
            Messages.Add(userMsg);
            ActiveConversation.Messages.Add(userMsg);
            if (ActiveConversation.Messages.Count(m => m.IsUser) == 1)
            {
                ActiveConversation.Title = prompt.Length > 34 ? prompt[..34] + "..." : prompt;
            }
            ActiveConversation.UpdatedAt = DateTime.Now;
            ActiveConversation.LastPreview = prompt;

            var assistantMsg = new ChatMessage
            {
                Sender = "SON",
                IsUser = false,
                IsLoading = true,
                ActivityPhase = "Retrieving memory & thinking...",
                Text = string.Empty,
                Timestamp = DateTime.Now,
            };
            Messages.Add(assistantMsg);
            ActiveConversation.Messages.Add(assistantMsg);

            IsSending = true;
            AssistantActivityText = "Thinking with local model...";
            _sendCts?.Dispose();
            _sendCts = new CancellationTokenSource();

            try
            {
                if (!_ipcClient.IsConnected)
                {
                    AssistantActivityText = "Connecting to Rust backend...";
                    bool connected = _backendProcessManager != null
                        ? await _backendProcessManager.EnsureBackendRunningAsync(_sendCts.Token)
                        : await _ipcClient.ConnectAsync(_sendCts.Token) && (await _ipcClient.HandshakeAsync("usr_primary", _sendCts.Token) != null);

                    if (!connected)
                    {
                        assistantMsg.IsLoading = false;
                        assistantMsg.ActivityPhase = "Failed";
                        string detail = _backendProcessManager?.LastError ?? "Named pipe '\\\\.\\pipe\\son_desktop_ipc' is unreachable.";
                        assistantMsg.Error = $"Unable to connect to SON Rust backend. {detail}";
                        assistantMsg.Text = $"Connection Error: Could not reach the SON Rust backend.\n\nDetails: {detail}";
                        ErrorMessage = assistantMsg.Error;
                        AssistantActivityText = "Backend Offline";
                        return;
                    }
                }

                string convId = ActiveConversation.ConversationId;
                var result = await _ipcClient.SendChatAsync(prompt, convId, _sendCts.Token);

                assistantMsg.IsLoading = false;
                if (result != null)
                {
                    assistantMsg.DurationMs = result.DurationMs;
                    assistantMsg.Text = !string.IsNullOrEmpty(result.Response)
                        ? result.Response
                        : (result.Error ?? "Turn completed with no output.");

                    if (result.ToolResults != null && result.ToolResults.Count > 0)
                    {
                        assistantMsg.ToolResults = result.ToolResults;
                    }

                    if (result.Status == "PENDING_APPROVAL" || result.Status == "awaiting_approval")
                    {
                        assistantMsg.ActivityPhase = "Waiting for approval";
                        assistantMsg.Text += "\n\nAction paused: Explicit approval is required in Security / Activity before proceeding.";
                        AssistantActivityText = "Waiting for Approval";
                    }
                    else if (!string.IsNullOrEmpty(result.Error))
                    {
                        assistantMsg.ActivityPhase = "Failed";
                        assistantMsg.Error = result.Error;
                        AssistantActivityText = "Completed with Error";
                    }
                    else
                    {
                        assistantMsg.ActivityPhase = result.ToolResults?.Count > 0 ? "Executed tool(s) & verified" : "Completed";
                        AssistantActivityText = $"Completed ({result.DurationMs:F0} ms)";
                    }

                    ActiveConversation.LastPreview = assistantMsg.Text.Length > 60
                        ? assistantMsg.Text[..60] + "..."
                        : assistantMsg.Text;
                }
                else
                {
                    assistantMsg.ActivityPhase = "Failed";
                    assistantMsg.Text = "No response received from the backend service.";
                    assistantMsg.Error = "Timeout or empty response.";
                    AssistantActivityText = "Failed";
                }
            }
            catch (OperationCanceledException)
            {
                assistantMsg.IsLoading = false;
                assistantMsg.ActivityPhase = "Cancelled";
                assistantMsg.Text = "Generation cancelled by operator.";
                AssistantActivityText = "Cancelled";
            }
            catch (Exception ex)
            {
                assistantMsg.IsLoading = false;
                assistantMsg.ActivityPhase = "Failed";
                assistantMsg.Error = ex.Message;
                assistantMsg.Text = $"Error processing request: {ex.Message}";
                ErrorMessage = ex.Message;
                AssistantActivityText = "Failed";
            }
            finally
            {
                IsSending = false;
                _sendCts?.Dispose();
                _sendCts = null;
                SaveConversations();
            }
        }

        [RelayCommand]
        private void StopGeneration()
        {
            if (IsSending && _sendCts != null)
            {
                _sendCts.Cancel();
            }
        }

        [RelayCommand]
        private void ClearChat()
        {
            Messages.Clear();
            var reset = new ChatMessage
            {
                Sender = "SON",
                IsUser = false,
                ActivityPhase = "Completed",
                Text = "Conversation view cleared. Start a fresh prompt below.",
                Timestamp = DateTime.Now,
            };
            Messages.Add(reset);
            if (ActiveConversation != null)
            {
                ActiveConversation.Messages.Clear();
                ActiveConversation.Messages.Add(reset);
                SaveConversations();
            }
        }

        [RelayCommand]
        private void CopyMessageText(string? text)
        {
            if (!string.IsNullOrEmpty(text))
            {
                try { Clipboard.SetText(text); } catch { }
            }
        }
    }
}
