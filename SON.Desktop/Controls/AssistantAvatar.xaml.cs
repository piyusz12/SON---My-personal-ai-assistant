using System;
using System.Windows;
using System.Windows.Controls;

namespace SON.Desktop.Controls
{
    public partial class AssistantAvatar : UserControl
    {
        public static readonly DependencyProperty AssistantNameProperty =
            DependencyProperty.Register(nameof(AssistantName), typeof(string), typeof(AssistantAvatar),
                new PropertyMetadata("Assistant", OnIdentityChanged));

        public static readonly DependencyProperty AvatarIdProperty =
            DependencyProperty.Register(nameof(AvatarId), typeof(string), typeof(AssistantAvatar),
                new PropertyMetadata("monogram", OnIdentityChanged));

        public static readonly DependencyProperty AvatarSizeProperty =
            DependencyProperty.Register(nameof(AvatarSize), typeof(double), typeof(AssistantAvatar),
                new PropertyMetadata(36.0, OnSizeChanged));

        public string AssistantName
        {
            get => (string)GetValue(AssistantNameProperty);
            set => SetValue(AssistantNameProperty, value);
        }

        public string AvatarId
        {
            get => (string)GetValue(AvatarIdProperty);
            set => SetValue(AvatarIdProperty, value);
        }

        public double AvatarSize
        {
            get => (double)GetValue(AvatarSizeProperty);
            set => SetValue(AvatarSizeProperty, value);
        }

        public string Monogram
        {
            get
            {
                string prefix = (AvatarId ?? string.Empty).ToLowerInvariant() switch
                {
                    "orb" => "◈",
                    "prism" => "◆",
                    "spark" => "✦",
                    "compass" => "◎",
                    "shield" => "❖",
                    _ => string.Empty,
                };
                if (!string.IsNullOrEmpty(prefix)) return prefix;

                string name = (AssistantName ?? string.Empty).Trim();
                if (string.IsNullOrEmpty(name)) return "A";
                string[] parts = name.Split(' ', StringSplitOptions.RemoveEmptyEntries);
                return parts.Length >= 2
                    ? $"{char.ToUpperInvariant(parts[0][0])}{char.ToUpperInvariant(parts[1][0])}"
                    : char.ToUpperInvariant(parts[0][0]).ToString();
            }
        }

        public CornerRadius CornerRadiusSize => new(Math.Round(AvatarSize / 3.2));
        public CornerRadius InnerCornerRadiusSize => new(Math.Max(4, Math.Round((AvatarSize - 4) / 3.2)));
        public double MonogramFontSize => Math.Max(11, Math.Round(AvatarSize * 0.42));

        public AssistantAvatar()
        {
            InitializeComponent();
        }

        private static void OnIdentityChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
        {
            if (d is AssistantAvatar av) av.InitialsText.Text = av.Monogram;
        }

        private static void OnSizeChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
        {
            if (d is AssistantAvatar av)
            {
                av.AvatarFrame.Width = av.AvatarSize;
                av.AvatarFrame.Height = av.AvatarSize;
                av.AvatarFrame.CornerRadius = av.CornerRadiusSize;
                av.InitialsText.FontSize = av.MonogramFontSize;
            }
        }
    }
}
