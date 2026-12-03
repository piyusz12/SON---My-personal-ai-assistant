// SON.Desktop/Models/ChatMessage.cs — Rich Chat Conversation, Markdown Segment & Tool Transparency Models
using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Text.RegularExpressions;
using CommunityToolkit.Mvvm.ComponentModel;

namespace SON.Desktop.Models
{
    public class ChatContentSegment
    {
        public bool IsCodeBlock { get; set; }
        public string Language { get; set; } = string.Empty;
        public string Content { get; set; } = string.Empty;
    }

    public partial class ConversationThread : ObservableObject
    {
        public string ConversationId { get; set; } = $"conv_{Guid.NewGuid():N}"[..16];

        [ObservableProperty]
        private string title = "New Conversation";

        [ObservableProperty]
        private string model = "llama3.2:latest";

        [ObservableProperty]
        private DateTime updatedAt = DateTime.Now;

        [ObservableProperty]
        private string lastPreview = "No messages yet";

        public ObservableCollection<ChatMessage> Messages { get; set; } = new();

        public string UpdatedAtText => UpdatedAt.ToString("MMM d, HH:mm");
    }

    public partial class ChatMessage : ObservableObject
    {
        private static readonly Regex FencedCodeRegex = new(
            @"```(?<lang>[a-zA-Z0-9_+\-#.]*)\r?\n(?<code>[\s\S]*?)```",
            RegexOptions.Compiled);

        public string Id { get; set; } = Guid.NewGuid().ToString("N");

        [ObservableProperty]
        private string sender = "User";

        [ObservableProperty]
        private string text = string.Empty;

        public DateTime Timestamp { get; set; } = DateTime.Now;

        [ObservableProperty]
        private bool isUser = true;

        public bool IsAssistant => !IsUser;

        [ObservableProperty]
        private bool isLoading = false;

        [ObservableProperty]
        private string activityPhase = "Completed"; // Thinking, Retrieving memory, Waiting for approval, Executing tool, Completed, Cancelled, Failed

        [ObservableProperty]
        private double durationMs = 0;

        [ObservableProperty]
        private string? error;

        [ObservableProperty]
        private List<ToolResultItem> toolResults = new();

        public bool HasTools => ToolResults != null && ToolResults.Count > 0;

        [ObservableProperty]
        private string? pendingApprovalId;

        public bool HasPendingApproval => !string.IsNullOrEmpty(PendingApprovalId);

        public string FormattedTime => Timestamp.ToString("HH:mm:ss");

        public string DurationLabel => DurationMs > 0 ? $"{DurationMs:F0} ms" : string.Empty;

        private List<ChatContentSegment> _segments = new();
        public List<ChatContentSegment> Segments => _segments;

        partial void OnTextChanged(string value)
        {
            _segments = ParseContentSegments(value);
            OnPropertyChanged(nameof(Segments));
        }

        public static List<ChatContentSegment> ParseContentSegments(string? raw)
        {
            var result = new List<ChatContentSegment>();
            if (string.IsNullOrEmpty(raw))
            {
                return result;
            }

            int pos = 0;
            foreach (Match m in FencedCodeRegex.Matches(raw))
            {
                if (m.Index > pos)
                {
                    string prose = raw[pos..m.Index].Trim();
                    if (!string.IsNullOrEmpty(prose))
                    {
                        result.Add(new ChatContentSegment { IsCodeBlock = false, Content = prose });
                    }
                }

                string lang = m.Groups["lang"].Value.Trim();
                string code = m.Groups["code"].Value.TrimEnd('\r', '\n');
                result.Add(new ChatContentSegment
                {
                    IsCodeBlock = true,
                    Language = string.IsNullOrEmpty(lang) ? "code" : lang,
                    Content = code,
                });

                pos = m.Index + m.Length;
            }

            if (pos < raw.Length)
            {
                string tail = raw[pos..].Trim();
                if (!string.IsNullOrEmpty(tail))
                {
                    result.Add(new ChatContentSegment { IsCodeBlock = false, Content = tail });
                }
            }

            if (result.Count == 0 && !string.IsNullOrWhiteSpace(raw))
            {
                result.Add(new ChatContentSegment { IsCodeBlock = false, Content = raw });
            }

            return result;
        }
    }
}
