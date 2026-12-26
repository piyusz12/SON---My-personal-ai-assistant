// SON.Desktop/ViewModels/ChatViewModel.cs — Multi-Conversation Local AI Chat Workspace ViewModel
//
// Architectural role in SON.Desktop:
//   - Manages multi-thread chat conversations persisted locally in `conversations.json` (capped at 40 threads).
//   - Coordinates prompt submission (`SendChatAsync`), automatic backend reconnect if disconnected, cancellation (`StopGeneration`),
//     inline tool-execution trace rendering, pending-approval indicators, and Ollama model switching.
//   - Keeps `Messages` synchronized with `ActiveConversation.Messages` while filtering sidebar threads via `ConversationSearchQuery`.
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
    /// <summary>
    /// ViewModel for the multi-conversation Chat workspace supporting local history, model switching,
    /// tool transparency, and cancellable inference turns.
    /// </summary>
    public partial class ChatViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly IBackendProcessManager? _backendProcessManager;
        private readonly IConfirmationService? _confirmationService;
        private string _historyPath;
        private string _activeProfileId = "prof_default";
        private CancellationTokenSource? _sendCts;
        private bool _syncingModelFromBackend;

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
        private string selectedModel = "qwen3.5:4b";

        [ObservableProperty]
        private string selectedAgentMode = "task";

        [ObservableProperty]
        private bool autoSpeakReplies = false;

        [ObservableProperty]
        private bool isVoiceListening = false;

        [ObservableProperty]
        private string activeAssistantName = "Assistant";

        [ObservableProperty]
        private string activeOperatingModeLabel = "Local";

        [ObservableProperty]
        private string activeAvatarId = "monogram";

        [ObservableProperty]
        private bool isConversationSidebarOpen = true;

        public ObservableCollection<string> AgentModes { get; } = new()
        {
            "ask", "research", "task", "computer_use", "automation", "developer"
        };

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

        /// <summary>
        /// Loads persisted conversation threads from disk (or creates a default session) and hooks connection status updates.
        /// </summary>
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
                UiThread.Run(() =>
                {
                    IsConnected = connected;
                    ErrorMessage = connected
                        ? null
                        : "Backend disconnected. Check that the SON Rust backend is running.";
                    AssistantActivityText = connected ? "Ready" : "Backend Offline";
                    if (connected)
                    {
                        _ = SyncBackendConversationsAsync();
                    }
                });
            };
            _ipcClient.ActiveModelChanged += (_, model) =>
            {
                if (string.IsNullOrWhiteSpace(model)) return;
                UiThread.Run(() =>
                {
                    _syncingModelFromBackend = true;
                    try
                    {
                        SelectedModel = model;
                    }
                    finally
                    {
                        _syncingModelFromBackend = false;
                    }
                });
            };

            LoadConversations();
            Messages.CollectionChanged += (_, _) => RefreshStarterDeckVisibility();
            RefreshStarterDeckVisibility();
            if (!string.IsNullOrWhiteSpace(_ipcClient.ActiveModel))
            {
                _syncingModelFromBackend = true;
                SelectedModel = _ipcClient.ActiveModel;
                _syncingModelFromBackend = false;
            }
        }

        /// <summary>Updates assistant display name, avatar, and operating mode label in Chat without reloading threads.</summary>
        public void SyncAssistantIdentity(string? assistantName, string? avatarId = null, string? operatingMode = null)
        {
            if (!string.IsNullOrWhiteSpace(assistantName))
            {
                ActiveAssistantName = assistantName.Trim();
            }
            if (!string.IsNullOrWhiteSpace(avatarId))
            {
                ActiveAvatarId = avatarId.Trim();
            }
            if (!string.IsNullOrWhiteSpace(operatingMode))
            {
                ActiveOperatingModeLabel = operatingMode switch
                {
                    "cloud_powered" => "Cloud",
                    "hybrid" => "Hybrid",
                    _ => "Local"
                };
            }
        }

        /// <summary>Switches local chat conversation persistence strictly to the active profile directory.</summary>
        public void SwitchProfileScope(string profileId, string? assistantName = null, string? profilesBaseDir = null)
        {
            if (string.IsNullOrWhiteSpace(profileId)) return;
            if (profileId.Contains("..") || profileId.Contains('/') || profileId.Contains('\\')) return;
            SaveConversations();
            _activeProfileId = profileId.Trim();
            string baseDir = profilesBaseDir ?? Path.Combine(SonPaths.DataRoot, "profiles");
            _historyPath = Path.Combine(baseDir, _activeProfileId, "conversations.json");
            if (!string.IsNullOrWhiteSpace(assistantName))
            {
                ActiveAssistantName = assistantName.Trim();
            }
            UiThread.Run(() =>
            {
                LoadConversations();
                RefreshStarterDeckVisibility();
            });
        }

        private void RefreshStarterDeckVisibility()
        {
            ShowStarterDeck = !Messages.Any(m => m.IsUser);
        }

        /// <summary>
        /// Deserializes up to local conversation threads from <c>conversations.json</c> and ensures Markdown segments are parsed.
        /// </summary>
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

        /// <summary>
        /// Persists the most recent 40 conversations to disk so chat history survives desktop restarts.
        /// </summary>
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

        /// <summary>Refreshes connection state and available Ollama models when the Chat view opens.</summary>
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
                _ = SyncBackendConversationsAsync();
            }
        }

        /// <summary>Fetches the local Ollama model list from the backend via <c>model_list</c>.</summary>
        [RelayCommand]
        public async Task RefreshModelsAsync()
        {
            if (!_ipcClient.IsConnected) return;
            try
            {
                var res = await _ipcClient.ListModelsAsync();
                if (res == null) return;

                UiThread.Run(() =>
                {
                    AvailableModels.Clear();
                    foreach (var m in res.Models) AvailableModels.Add(m);
                    if (!string.IsNullOrWhiteSpace(res.ActiveModel))
                    {
                        _syncingModelFromBackend = true;
                        try { SelectedModel = res.ActiveModel; }
                        finally { _syncingModelFromBackend = false; }
                    }
                });
            }
            catch { }
        }

        partial void OnSelectedModelChanged(string value)
        {
            if (_syncingModelFromBackend || string.IsNullOrWhiteSpace(value)) return;
            if (_ipcClient.IsConnected && !string.Equals(_ipcClient.ActiveModel, value, StringComparison.Ordinal))
            {
                _ = _ipcClient.SetActiveModelAsync(value);
            }
        }

        [RelayCommand]
        public void NewConversation()
        {
            var thread = CreateDefaultConversation();
            if (string.IsNullOrWhiteSpace(thread.ConversationId))
            {
                thread.ConversationId = $"conv_{Guid.NewGuid():N}";
            }
            thread.Model = SelectedModel;
            Conversations.Insert(0, thread);
            SelectConversation(thread);
            ApplyConversationFilter();
            SaveConversations();
            if (_ipcClient.IsConnected)
            {
                _ = CreateBackendConversationAsync(thread);
            }
        }

        private async Task CreateBackendConversationAsync(ConversationThread thread)
        {
            try
            {
                // Preserve the pre-assigned ConversationId so early messages never race a post-hoc ID swap.
                var created = await _ipcClient.CreateConversationAsync(thread.Title);
                if (created == null)
                {
                    System.Diagnostics.Debug.WriteLine($"[ChatViewModel] Backend conversation create returned null for '{thread.Title}'.");
                }
            }
            catch (Exception ex)
            {
                System.Diagnostics.Debug.WriteLine($"[ChatViewModel] Failed creating backend conversation: {ex.Message}");
            }
        }

        /// <summary>Synchronizes persisted backend SQLite conversations for the active profile with local UI threads.</summary>
        public async Task SyncBackendConversationsAsync()
        {
            if (!_ipcClient.IsConnected) return;
            try
            {
                var remote = await _ipcClient.ListConversationsAsync();
                if (remote.Count == 0) return;

                UiThread.Run(() =>
                {
                    var existingById = Conversations
                        .Where(c => !string.IsNullOrWhiteSpace(c.ConversationId))
                        .ToDictionary(c => c.ConversationId, StringComparer.Ordinal);
                    bool changed = false;
                    foreach (var rec in remote)
                    {
                        if (rec.Archived || string.IsNullOrWhiteSpace(rec.ConversationId))
                        {
                            continue;
                        }
                        if (existingById.TryGetValue(rec.ConversationId, out var existing))
                        {
                            if (!string.IsNullOrWhiteSpace(rec.Title) && existing.Title != rec.Title)
                            {
                                existing.Title = rec.Title;
                                changed = true;
                            }
                            continue;
                        }
                        var thread = new ConversationThread
                        {
                            ConversationId = rec.ConversationId,
                            Title = string.IsNullOrWhiteSpace(rec.Title) ? "Conversation" : rec.Title,
                            LastPreview = string.IsNullOrWhiteSpace(rec.Summary) ? "Synced from backend memory" : rec.Summary,
                            UpdatedAt = DateTime.TryParse(rec.UpdatedAt, out var dt) ? dt : DateTime.Now,
                        };
                        Conversations.Add(thread);
                        changed = true;
                    }
                    if (changed)
                    {
                        ApplyConversationFilter();
                        SaveConversations();
                    }
                });
            }
            catch (Exception ex)
            {
                System.Diagnostics.Debug.WriteLine($"[ChatViewModel] Failed syncing backend conversations: {ex.Message}");
            }
        }

        private ConversationThread? _renderedConversation;

        partial void OnActiveConversationChanged(ConversationThread? value)
        {
            if (value != null && !ReferenceEquals(_renderedConversation, value))
            {
                SyncConversationMessages(value);
            }
        }

        /// <summary>Switches the active conversation thread and reloads <see cref="Messages"/>.</summary>
        [RelayCommand]
        public void SelectConversation(ConversationThread? thread)
        {
            if (thread == null) return;
            _renderedConversation = thread;
            ActiveConversation = thread;
            SyncConversationMessages(thread);
        }

        private void SyncConversationMessages(ConversationThread thread)
        {
            _renderedConversation = thread;
            Messages.Clear();
            foreach (var m in thread.Messages)
            {
                Messages.Add(m);
            }
            if (_ipcClient.IsConnected && !thread.Messages.Any(m => m.IsUser))
            {
                _ = HydrateBackendConversationMessagesAsync(thread);
            }
        }

        private async Task HydrateBackendConversationMessagesAsync(ConversationThread thread)
        {
            try
            {
                var remoteMsgs = await _ipcClient.GetConversationMessagesAsync(thread.ConversationId, 100);
                if (remoteMsgs.Count == 0) return;

                UiThread.Run(() =>
                {
                    if (thread.Messages.Any(m => m.IsUser)) return;
                    thread.Messages.Clear();
                    foreach (var rm in remoteMsgs)
                    {
                        bool isUser = string.Equals(rm.Role, "user", StringComparison.OrdinalIgnoreCase);
                        thread.Messages.Add(new ChatMessage
                        {
                            Sender = isUser ? "You" : ActiveAssistantName,
                            IsUser = isUser,
                            ActivityPhase = "Completed",
                            Text = rm.Content,
                            Timestamp = DateTime.TryParse(rm.CreatedAt, out var dt) ? dt : DateTime.Now,
                        });
                    }
                    if (ReferenceEquals(ActiveConversation, thread))
                    {
                        Messages.Clear();
                        foreach (var m in thread.Messages) Messages.Add(m);
                        RefreshStarterDeckVisibility();
                    }
                    SaveConversations();
                });
            }
            catch { }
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
                string trimmed = RenameTitleInput.Trim();
                ActiveConversation.Title = trimmed;
                SaveConversations();
                if (_ipcClient.IsConnected)
                {
                    _ = _ipcClient.RenameConversationAsync(ActiveConversation.ConversationId, trimmed);
                }
            }
            IsRenamingActive = false;
        }

        /// <summary>Prompts for confirmation (if configured) and removes a conversation thread from local &amp; backend history.</summary>
        [RelayCommand]
        public async Task DeleteConversationAsync(ConversationThread? thread)
        {
            var target = thread ?? ActiveConversation;
            if (target == null) return;

            if (_confirmationService != null)
            {
                bool ok = await _confirmationService.ConfirmAsync(
                    "Delete Conversation",
                    $"Delete conversation '{target.Title}' from history? This cannot be undone.",
                    "Delete",
                    isDanger: true);
                if (!ok) return;
            }

            if (_ipcClient.IsConnected)
            {
                _ = _ipcClient.DeleteConversationAsync(target.ConversationId);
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

        /// <summary>
        /// Appends the user message and a loading assistant placeholder, ensures backend IPC connectivity,
        /// calls <c>chat_send</c>, and updates tool traces, approval prompts, and persisted history.
        /// </summary>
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
                string autoTitle = prompt.Length > 34 ? prompt[..34] + "..." : prompt;
                ActiveConversation.Title = autoTitle;
                if (_ipcClient.IsConnected)
                {
                    _ = _ipcClient.RenameConversationAsync(ActiveConversation.ConversationId, autoTitle);
                }
            }
            ActiveConversation.UpdatedAt = DateTime.Now;
            ActiveConversation.LastPreview = prompt;

            var assistantMsg = new ChatMessage
            {
                Sender = ActiveAssistantName,
                IsUser = false,
                IsLoading = true,
                ActivityPhase = "Thinking...",
                AgentModeLabel = SelectedAgentMode,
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
                var streamedText = new System.Text.StringBuilder();
                var result = await _ipcClient.SendChatV5StreamAsync(
                    prompt,
                    convId,
                    SelectedAgentMode,
                    null,
                    null,
                    cloudConfirmed: false,
                    ev =>
                    {
                        UiThread.Run(() =>
                        {
                            switch (ev.Kind)
                            {
                                case "phase":
                                    if (!string.IsNullOrWhiteSpace(ev.Label))
                                    {
                                        assistantMsg.ActivityPhase = ev.Label;
                                        AssistantActivityText = ev.Label;
                                    }
                                    break;
                                case "tool_call_start":
                                    if (!string.IsNullOrWhiteSpace(ev.Name))
                                    {
                                        assistantMsg.ActivityPhase = $"Running `{ev.Name}`...";
                                        AssistantActivityText = $"Executing tool {ev.Name}...";
                                    }
                                    break;
                                case "tool_result":
                                    if (!string.IsNullOrWhiteSpace(ev.ToolName))
                                    {
                                        var updatedTools = assistantMsg.ToolResults != null
                                            ? new List<ToolResultItem>(assistantMsg.ToolResults)
                                            : new List<ToolResultItem>();
                                        updatedTools.Add(new ToolResultItem
                                        {
                                            ToolName = ev.ToolName,
                                            Success = ev.Success ?? false,
                                            Output = ev.Preview ?? string.Empty,
                                        });
                                        assistantMsg.ToolResults = updatedTools;
                                        assistantMsg.ActivityPhase = (ev.Success ?? false)
                                            ? $"Finished `{ev.ToolName}`"
                                            : $"`{ev.ToolName}` reported an issue";
                                    }
                                    break;
                                case "metadata":
                                    if (!string.IsNullOrWhiteSpace(ev.AssistantName))
                                    {
                                        ActiveAssistantName = ev.AssistantName;
                                        assistantMsg.Sender = ev.AssistantName;
                                    }
                                    if (!string.IsNullOrWhiteSpace(ev.OperatingMode))
                                    {
                                        ActiveOperatingModeLabel = ev.OperatingMode switch
                                        {
                                            "cloud_powered" => "Cloud",
                                            "hybrid" => "Hybrid",
                                            _ => "Local"
                                        };
                                    }
                                    if (!string.IsNullOrWhiteSpace(ev.ProviderId))
                                    {
                                        string mName = ev.Model ?? string.Empty;
                                        assistantMsg.ProviderBadge = ev.IsLocal == true
                                            ? $"Local ({mName})"
                                            : $"{ev.ProviderId} ({mName})";
                                    }
                                    if (ev.EstimatedCostUsd.HasValue)
                                    {
                                        assistantMsg.CostLabel = ev.EstimatedCostUsd.Value == 0
                                            ? "$0 (local)"
                                            : $"${ev.EstimatedCostUsd.Value:F4}";
                                    }
                                    break;
                                case "error":
                                    if (!string.IsNullOrWhiteSpace(ev.Message))
                                    {
                                        assistantMsg.Error = ev.Message;
                                        assistantMsg.ActivityPhase = "Stream Error";
                                    }
                                    break;
                                case "text_delta":
                                    if (!string.IsNullOrEmpty(ev.Text))
                                    {
                                        assistantMsg.IsLoading = false;
                                        assistantMsg.ActivityPhase = "Streaming...";
                                        AssistantActivityText = "Streaming response...";
                                        streamedText.Append(ev.Text);
                                        assistantMsg.Text = streamedText.ToString();
                                    }
                                    break;
                            }
                        });
                    },
                    _sendCts.Token);

                assistantMsg.IsLoading = false;
                if (result != null)
                {
                    assistantMsg.DurationMs = result.DurationMs;
                    ApplyExecutionMetadata(assistantMsg, result, prompt);
                    string finalText = !string.IsNullOrEmpty(result.Response)
                        ? result.Response
                        : (streamedText.Length > 0 ? streamedText.ToString() : (result.Error ?? "Turn completed with no output."));
                    assistantMsg.Text = finalText;

                    if (result.ToolResults != null && result.ToolResults.Count > 0)
                    {
                        assistantMsg.ToolResults = result.ToolResults;
                    }

                    if (assistantMsg.RequiresCloudConfirmation)
                    {
                        assistantMsg.ActivityPhase = "Cloud privacy confirmation required";
                        AssistantActivityText = "Awaiting Cloud Consent";
                    }
                    else if (string.Equals(result.Status, "pending_approval", StringComparison.OrdinalIgnoreCase) ||
                             string.Equals(result.Status, "awaiting_approval", StringComparison.OrdinalIgnoreCase))
                    {
                        assistantMsg.ActivityPhase = "Waiting for approval";
                        if (string.IsNullOrWhiteSpace(assistantMsg.Text))
                        {
                            assistantMsg.Text = "Action paused: Explicit approval is required in Security / Activity before proceeding.";
                        }
                        else if (!assistantMsg.Text.Contains("approval", StringComparison.OrdinalIgnoreCase))
                        {
                            assistantMsg.Text += "\n\nAction paused: Explicit approval is required in Security / Activity before proceeding.";
                        }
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
                        if (AutoSpeakReplies && !string.IsNullOrWhiteSpace(assistantMsg.Text))
                        {
                            _ = SpeakTextSafeAsync(assistantMsg.Text);
                        }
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
                assistantMsg.Text = string.IsNullOrWhiteSpace(assistantMsg.Text)
                    ? "Generation cancelled by operator."
                    : assistantMsg.Text + "\n\n[Generation cancelled by operator]";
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
                var cts = _sendCts;
                _sendCts = null;
                try { cts?.Dispose(); } catch { }
                SaveConversations();
            }
        }

        /// <summary>Cancels the currently in-flight chat request.</summary>
        [RelayCommand]
        private void StopGeneration()
        {
            var cts = _sendCts;
            if (IsSending && cts != null)
            {
                try { cts.Cancel(); } catch (ObjectDisposedException) { }
            }
        }

        [RelayCommand]
        private void ClearChat()
        {
            Messages.Clear();
            var reset = new ChatMessage
            {
                Sender = ActiveAssistantName,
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

        [RelayCommand]
        private async Task ConfirmCloudSendAsync(ChatMessage? msg)
        {
            if (msg == null || string.IsNullOrWhiteSpace(msg.OriginalPromptForConfirmation) || IsSending) return;
            msg.RequiresCloudConfirmation = false;
            msg.IsLoading = true;
            msg.ActivityPhase = "Sending confirmed cloud request...";
            IsSending = true;
            try
            {
                var convId = ActiveConversation?.ConversationId ?? "conv_desktop";
                var result = await _ipcClient.SendChatV5Async(
                    msg.OriginalPromptForConfirmation,
                    convId,
                    SelectedAgentMode,
                    null,
                    msg.CloudConfirmationProviderId,
                    cloudConfirmed: true);
                msg.IsLoading = false;
                if (result != null)
                {
                    msg.DurationMs = result.DurationMs;
                    ApplyExecutionMetadata(msg, result, msg.OriginalPromptForConfirmation);
                    if (result.ToolResults != null && result.ToolResults.Count > 0)
                    {
                        msg.ToolResults = result.ToolResults;
                    }
                    msg.Text = !string.IsNullOrEmpty(result.Response) ? result.Response : (result.Error ?? "Completed.");
                    msg.ActivityPhase = string.IsNullOrEmpty(result.Error) ? "Completed" : "Failed";
                    msg.Error = result.Error;
                }
            }
            finally
            {
                IsSending = false;
                SaveConversations();
            }
        }

        private void ApplyExecutionMetadata(ChatMessage msg, ChatResult result, string originalPrompt)
        {
            var meta = result.ExecutionMetadata;
            if (meta == null) return;
            if (meta.TryGetValue("assistant_name", out var an) && an.ValueKind == JsonValueKind.String)
            {
                ActiveAssistantName = an.GetString() ?? ActiveAssistantName;
                msg.Sender = ActiveAssistantName;
            }
            if (meta.TryGetValue("operating_mode", out var om) && om.ValueKind == JsonValueKind.String)
            {
                ActiveOperatingModeLabel = om.GetString() switch
                {
                    "cloud_powered" => "Cloud",
                    "hybrid" => "Hybrid",
                    _ => "Local"
                };
            }
            if (meta.TryGetValue("provider_id", out var pid) && pid.ValueKind == JsonValueKind.String)
            {
                bool isLocal = meta.TryGetValue("is_local", out var loc) && loc.ValueKind == JsonValueKind.True;
                string model = meta.TryGetValue("model", out var mdl) && mdl.ValueKind == JsonValueKind.String ? mdl.GetString() ?? string.Empty : string.Empty;
                msg.ProviderBadge = isLocal ? $"Local ({model})" : $"{pid.GetString()} ({model})";
            }
            if (meta.TryGetValue("estimated_cost_usd", out var costEl) && costEl.ValueKind == JsonValueKind.Number)
            {
                double usd = costEl.GetDouble();
                msg.CostLabel = usd == 0 ? "$0 (local)" : $"${usd:F4}";
            }
            if (meta.TryGetValue("cloud_confirmation_required", out var cc) && cc.ValueKind == JsonValueKind.True)
            {
                msg.RequiresCloudConfirmation = true;
                msg.OriginalPromptForConfirmation = originalPrompt;
                if (meta.TryGetValue("privacy_preview", out var pv) && pv.ValueKind == JsonValueKind.Object)
                {
                    if (pv.TryGetProperty("summary", out var sum))
                        msg.CloudConfirmationSummary = sum.GetString() ?? "Confirm transmitting prompt to cloud provider.";
                    if (pv.TryGetProperty("target_provider_id", out var tpid))
                        msg.CloudConfirmationProviderId = tpid.GetString();
                }
            }
        }

        [RelayCommand]
        private void ToggleConversationSidebar() => IsConversationSidebarOpen = !IsConversationSidebarOpen;

        [RelayCommand]
        private void ToggleAutoSpeak() => AutoSpeakReplies = !AutoSpeakReplies;

        [RelayCommand]
        private async Task SpeakTextSafeAsync(string? text)
        {
            if (string.IsNullOrWhiteSpace(text) || !_ipcClient.IsConnected) return;
            try
            {
                await _ipcClient.VoiceSpeakWithOptionsAsync(text, "auto", null);
            }
            catch { }
        }

        /// <summary>Captures a voice prompt via WASAPI microphone and executes it in active chat mode.</summary>
        [RelayCommand(AllowConcurrentExecutions = true)]
        private async Task ToggleVoicePromptAsync()
        {
            if (IsVoiceListening)
            {
                await _ipcClient.VoiceStopAsync();
                IsVoiceListening = false;
                AssistantActivityText = "Voice stopped";
                return;
            }
            if (IsSending) return;
            if (!_ipcClient.IsConnected && !await _ipcClient.ConnectAsync())
            {
                ErrorMessage = "Connect the SON Rust backend first to use voice.";
                return;
            }

            IsVoiceListening = true;
            AssistantActivityText = "Listening on microphone...";
            try
            {
                var caps = await _ipcClient.GetSttCapabilitiesAsync();
                string sttLang = caps?.Capabilities.HindiHinglishOfflineAvailable == true ? "auto" : "en-IN";
                var outcome = await _ipcClient.VoiceListenAdvancedAsync(
                    8,
                    sttLang,
                    null,
                    null,
                    speakResponse: false,
                    agentMode: SelectedAgentMode,
                    autoChat: false);
                if (!string.IsNullOrWhiteSpace(outcome.Transcript))
                {
                    InputText = outcome.Transcript;
                    IsVoiceListening = false;
                    bool prevSpeak = AutoSpeakReplies;
                    AutoSpeakReplies = true;
                    try
                    {
                        await SendMessageAsync();
                    }
                    finally
                    {
                        AutoSpeakReplies = prevSpeak;
                    }
                }
                else
                {
                    AssistantActivityText = outcome.Success
                        ? "No speech heard — try speaking again"
                        : (string.IsNullOrWhiteSpace(outcome.Response) ? "Voice capture failed" : outcome.Response);
                }
            }
            catch (Exception ex)
            {
                ErrorMessage = $"Voice input failed: {ex.Message}";
            }
            finally
            {
                IsVoiceListening = false;
            }
        }

        [RelayCommand]
        private async Task RetryMessageAsync(ChatMessage? failedMsg)
        {
            if (IsSending || failedMsg == null) return;
            int idx = Messages.IndexOf(failedMsg);
            string? prompt = null;
            for (int i = idx - 1; i >= 0; i--)
            {
                if (Messages[i].IsUser && !string.IsNullOrWhiteSpace(Messages[i].Text))
                {
                    prompt = Messages[i].Text;
                    break;
                }
            }
            if (string.IsNullOrWhiteSpace(prompt)) return;
            InputText = prompt;
            await SendMessageAsync();
        }
    }
}
