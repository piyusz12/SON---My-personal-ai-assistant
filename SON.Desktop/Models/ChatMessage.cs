// SON.Desktop/Models/ChatMessage.cs — Rich Chat Conversation, Markdown Segment & Tool Transparency Models
//
// Architectural role in SON.Desktop:
//   - Observable models backing ChatViewModel and ChatView: ConversationThread, ChatMessage, and ChatContentSegment.
//   - Automatically parses fenced Markdown code blocks (```lang ... ```) whenever ChatMessage.Text changes so
//     the XAML ItemsControl can render prose and syntax-styled code cards distinctly.
using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Text.RegularExpressions;
using CommunityToolkit.Mvvm.ComponentModel;

namespace SON.Desktop.Models
{
    /// <summary>
    /// Represents either a prose block or a fenced code block extracted from an assistant response.
    /// </summary>
    public class ChatContentSegment
    {
        public bool IsCodeBlock { get; set; }
        public string Language { get; set; } = string.Empty;
        public string Content { get; set; } = string.Empty;
        public List<ChatFormattedLine> FormattedLines { get; set; } = new();
    }

    public class ChatFormattedLine
    {
        public string Text { get; set; } = string.Empty;
        public bool IsHeading { get; set; }
        public double FontSize { get; set; } = 14;
        public bool IsBullet { get; set; }
        public bool IsMonospace { get; set; }
    }

    /// <summary>
    /// Observable chat conversation thread holding its ordered message transcript and metadata.
    /// </summary>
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

    /// <summary>
    /// Observable single chat message with loading phase, tool execution traces, approval badge, and parsed segments.
    /// </summary>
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
        [NotifyPropertyChangedFor(nameof(IsAssistant))]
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
        [NotifyPropertyChangedFor(nameof(HasTools))]
        private List<ToolResultItem> toolResults = new();

        public bool HasTools => ToolResults != null && ToolResults.Count > 0;

        [ObservableProperty]
        [NotifyPropertyChangedFor(nameof(HasPendingApproval))]
        private string? pendingApprovalId;

        [ObservableProperty]
        private string providerBadge = string.Empty;

        [ObservableProperty]
        private string agentModeLabel = string.Empty;

        [ObservableProperty]
        private string costLabel = string.Empty;

        [ObservableProperty]
        private bool requiresCloudConfirmation = false;

        [ObservableProperty]
        private string cloudConfirmationSummary = string.Empty;

        [ObservableProperty]
        private string? cloudConfirmationProviderId;

        [ObservableProperty]
        private string? originalPromptForConfirmation;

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

        /// <summary>
        /// Splits raw Markdown text into alternating prose and fenced code <see cref="ChatContentSegment"/> items.
        /// </summary>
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
                        result.Add(new ChatContentSegment
                        {
                            IsCodeBlock = false,
                            Content = prose,
                            FormattedLines = FormatProseLines(prose)
                        });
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
                    result.Add(new ChatContentSegment
                    {
                        IsCodeBlock = false,
                        Content = tail,
                        FormattedLines = FormatProseLines(tail)
                    });
                }
            }

            if (result.Count == 0 && !string.IsNullOrWhiteSpace(raw))
            {
                result.Add(new ChatContentSegment
                {
                    IsCodeBlock = false,
                    Content = raw,
                    FormattedLines = FormatProseLines(raw)
                });
            }

            return result;
        }

        private static List<ChatFormattedLine> FormatProseLines(string prose)
        {
            var lines = new List<ChatFormattedLine>();
            foreach (string rawLine in prose.Replace("\r\n", "\n").Split('\n'))
            {
                string trimmed = rawLine.Trim();
                if (trimmed.StartsWith("### ", StringComparison.Ordinal))
                    lines.Add(new ChatFormattedLine { Text = trimmed[4..], IsHeading = true, FontSize = 15 });
                else if (trimmed.StartsWith("## ", StringComparison.Ordinal))
                    lines.Add(new ChatFormattedLine { Text = trimmed[3..], IsHeading = true, FontSize = 16.5 });
                else if (trimmed.StartsWith("# ", StringComparison.Ordinal))
                    lines.Add(new ChatFormattedLine { Text = trimmed[2..], IsHeading = true, FontSize = 18.5 });
                else if (trimmed.StartsWith("- ", StringComparison.Ordinal) || trimmed.StartsWith("* ", StringComparison.Ordinal))
                    lines.Add(new ChatFormattedLine { Text = "•  " + trimmed[2..], IsBullet = true });
                else if (trimmed.StartsWith("|", StringComparison.Ordinal) && trimmed.EndsWith("|", StringComparison.Ordinal))
                    lines.Add(new ChatFormattedLine { Text = trimmed, IsMonospace = true, FontSize = 12.5 });
                else
                    lines.Add(new ChatFormattedLine { Text = rawLine });
            }
            return lines;
        }
    }
}
