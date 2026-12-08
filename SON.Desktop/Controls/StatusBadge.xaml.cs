using System.Windows;
using System.Windows.Controls;
using System.Windows.Shapes;

namespace SON.Desktop.Controls
{
    public partial class StatusBadge : UserControl
    {
        public static readonly DependencyProperty TextProperty =
            DependencyProperty.Register(nameof(Text), typeof(string), typeof(StatusBadge), new PropertyMetadata(string.Empty));

        public static readonly DependencyProperty ToneProperty =
            DependencyProperty.Register(nameof(Tone), typeof(string), typeof(StatusBadge),
                new PropertyMetadata("Neutral", OnToneChanged));

        public string Text
        {
            get => (string)GetValue(TextProperty);
            set => SetValue(TextProperty, value);
        }

        public string Tone
        {
            get => (string)GetValue(ToneProperty);
            set => SetValue(ToneProperty, value);
        }

        public StatusBadge()
        {
            InitializeComponent();
            Loaded += (_, _) => ApplyTone();
        }

        private static void OnToneChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
        {
            if (d is StatusBadge b) b.ApplyTone();
        }

        private void ApplyTone()
        {
            string tone = (Tone ?? "Neutral").ToLowerInvariant();
            (string bg, string border, string fg) = tone switch
            {
                "success" or "ready" or "completed" or "connected" => ("SuccessSubtleBrush", "SuccessBrush", "SuccessBrush"),
                "warning" or "waiting" or "recovery" => ("WarningSubtleBrush", "WarningBrush", "WarningBrush"),
                "error" or "failed" or "blocked" => ("ErrorSubtleBrush", "ErrorBrush", "ErrorBrush"),
                "info" or "running" or "working" => ("InfoSubtleBrush", "InfoBrush", "InfoBrush"),
                "accent" => ("AccentSubtleBrush", "AccentBrush", "AccentTextBrush"),
                _ => ("ElevatedSurfaceBrush", "BorderBrush", "TextSecondaryBrush"),
            };

            SetResource(PillBorder, Border.BackgroundProperty, bg);
            SetResource(PillBorder, Border.BorderBrushProperty, border);
            SetResource(Dot, Shape.FillProperty, fg);
            SetResource(Label, TextBlock.ForegroundProperty, tone == "neutral" ? "TextPrimaryBrush" : fg);
        }

        private static void SetResource(FrameworkElement el, DependencyProperty prop, string key)
        {
            el.SetResourceReference(prop, key);
        }
    }
}
