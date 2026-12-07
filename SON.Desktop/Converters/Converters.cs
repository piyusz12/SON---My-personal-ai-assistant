// SON.Desktop/Converters/Converters.cs — Theme-Aware WPF Value Converters
//
// Architectural role in SON.Desktop:
//   - Provides XAML-bindable IValueConverter implementations used across views for visibility,
//     negation, active-page highlighting, risk/audit/health color coding, and sidebar sizing.
//   - Brush-returning converters resolve dynamic theme resources from Application.Current first and
//     fall back to frozen SolidColorBrush instances so design-time and headless tests remain safe.
using System;
using System.Globalization;
using System.Windows;
using System.Windows.Data;
using System.Windows.Media;

namespace SON.Desktop.Converters
{
    /// <summary>
    /// Converts a <see cref="bool"/> to <see cref="Visibility.Visible"/> or <see cref="Visibility.Collapsed"/>,
    /// optionally inverting the logic via <see cref="Invert"/>.
    /// </summary>
    public class BoolToVisibilityConverter : IValueConverter
    {
        public bool Invert { get; set; } = false;

        public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        {
            bool b = value is bool val && val;
            if (Invert) b = !b;
            return b ? Visibility.Visible : Visibility.Collapsed;
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
            => value is Visibility v && (Invert ? v != Visibility.Visible : v == Visibility.Visible);
    }

    /// <summary>
    /// Negates a boolean binding value symmetrically for TwoWay or OneWay bindings.
    /// </summary>
    public class InverseBoolConverter : IValueConverter
    {
        public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
            => value is bool b && !b;

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
            => value is bool b && !b;
    }

    /// <summary>
    /// Evaluates whether a bound object (or non-whitespace string) is present as a boolean.
    /// </summary>
    public class NotNullToBoolConverter : IValueConverter
    {
        public bool Invert { get; set; } = false;

        public object Convert(object? value, Type targetType, object parameter, CultureInfo culture)
        {
            bool hasValue = value != null;
            if (value is string s) hasValue = !string.IsNullOrWhiteSpace(s);
            if (Invert) hasValue = !hasValue;
            return hasValue;
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
            => throw new NotImplementedException();
    }

    /// <summary>
    /// Shows an element when the bound value is null or whitespace (or non-null when <see cref="Invert"/> is true).
    /// </summary>
    public class NullToVisibilityConverter : IValueConverter
    {
        public bool Invert { get; set; } = false;

        public object Convert(object? value, Type targetType, object parameter, CultureInfo culture)
        {
            bool isNull = value == null;
            if (value is string s) isNull = string.IsNullOrWhiteSpace(s);
            if (Invert) isNull = !isNull;
            return isNull ? Visibility.Visible : Visibility.Collapsed;
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
            => throw new NotImplementedException();
    }

    /// <summary>
    /// Internal utility for creating thread-safe frozen brushes and looking up active theme brushes.
    /// </summary>
    internal static class BrushHelper
    {
        public static SolidColorBrush CreateFrozen(byte r, byte g, byte b)
        {
            var brush = new SolidColorBrush(Color.FromRgb(r, g, b));
            brush.Freeze();
            return brush;
        }

        public static Brush ResolveThemeBrush(string key, Brush fallback)
        {
            try
            {
                if (Application.Current?.TryFindResource(key) is Brush b)
                    return b;
            }
            catch { }
            return fallback;
        }
    }

    /// <summary>
    /// Returns the active selection brush when the bound <c>ActivePage</c> matches the converter parameter.
    /// </summary>
    public class PageToNavBackgroundConverter : IValueConverter
    {
        private static readonly Brush FallbackSelected = BrushHelper.CreateFrozen(30, 43, 66);

        public object Convert(object? value, Type targetType, object? parameter, CultureInfo culture)
        {
            if (value == null || parameter == null) return Brushes.Transparent;
            bool isMatch = string.Equals(value.ToString(), parameter.ToString(), StringComparison.OrdinalIgnoreCase);
            return isMatch ? BrushHelper.ResolveThemeBrush("SelectedBrush", FallbackSelected) : Brushes.Transparent;
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Returns accent or secondary text brushes for sidebar navigation items based on active page match.
    /// </summary>
    public class PageToNavForegroundConverter : IValueConverter
    {
        private static readonly Brush FallbackActive = BrushHelper.CreateFrozen(96, 165, 250);
        private static readonly Brush FallbackInactive = BrushHelper.CreateFrozen(184, 196, 212);

        public object Convert(object? value, Type targetType, object? parameter, CultureInfo culture)
        {
            if (value == null || parameter == null)
                return BrushHelper.ResolveThemeBrush("TextSecondaryBrush", FallbackInactive);
            bool isMatch = string.Equals(value.ToString(), parameter.ToString(), StringComparison.OrdinalIgnoreCase);
            return isMatch
                ? BrushHelper.ResolveThemeBrush("AccentTextBrush", FallbackActive)
                : BrushHelper.ResolveThemeBrush("TextSecondaryBrush", FallbackInactive);
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Shows the left active-pill indicator only for the currently selected navigation page.
    /// </summary>
    public class PageToIndicatorVisibilityConverter : IValueConverter
    {
        public object Convert(object? value, Type targetType, object? parameter, CultureInfo culture)
        {
            if (value == null || parameter == null) return Visibility.Collapsed;
            bool isMatch = string.Equals(value.ToString(), parameter.ToString(), StringComparison.OrdinalIgnoreCase);
            return isMatch ? Visibility.Visible : Visibility.Collapsed;
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Maps security/workflow risk levels (CRITICAL, HIGH, MEDIUM, LOW) to semantic severity brushes.
    /// </summary>
    public class RiskToColorConverter : IValueConverter
    {
        private static readonly Brush CriticalBrush = BrushHelper.CreateFrozen(220, 38, 38);
        private static readonly Brush HighBrush = BrushHelper.CreateFrozen(234, 88, 12);
        private static readonly Brush MediumBrush = BrushHelper.CreateFrozen(217, 119, 6);
        private static readonly Brush LowBrush = BrushHelper.CreateFrozen(5, 150, 105);

        public object Convert(object? value, Type targetType, object parameter, CultureInfo culture)
        {
            string risk = value?.ToString()?.ToUpperInvariant() ?? "LOW";
            return risk switch
            {
                "CRITICAL" => CriticalBrush,
                "HIGH" => HighBrush,
                "MEDIUM" => MediumBrush,
                _ => LowBrush,
            };
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Maps backend IPC connection state (<c>true</c>/<c>false</c>) to success or error indicator brushes.
    /// </summary>
    public class ConnectionStatusToBrushConverter : IValueConverter
    {
        private static readonly Brush FallbackConnected = BrushHelper.CreateFrozen(16, 185, 129);
        private static readonly Brush FallbackDisconnected = BrushHelper.CreateFrozen(239, 68, 68);

        public object Convert(object? value, Type targetType, object parameter, CultureInfo culture)
        {
            bool isConnected = value is bool b && b;
            return isConnected
                ? BrushHelper.ResolveThemeBrush("SuccessBrush", FallbackConnected)
                : BrushHelper.ResolveThemeBrush("ErrorBrush", FallbackDisconnected);
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Classifies audit/activity event strings into Success, Error, Warning, or neutral theme brushes.
    /// </summary>
    public class AuditEventColorConverter : IValueConverter
    {
        private static readonly Brush FallbackSuccess = BrushHelper.CreateFrozen(16, 185, 129);
        private static readonly Brush FallbackError = BrushHelper.CreateFrozen(239, 68, 68);
        private static readonly Brush FallbackWarning = BrushHelper.CreateFrozen(245, 158, 11);
        private static readonly Brush FallbackMuted = BrushHelper.CreateFrozen(125, 141, 163);

        public object Convert(object? value, Type targetType, object parameter, CultureInfo culture)
        {
            string text = value?.ToString() ?? string.Empty;
            if (text.Contains("ALLOWED", StringComparison.OrdinalIgnoreCase) ||
                text.Contains("SUCCESS", StringComparison.OrdinalIgnoreCase) ||
                text.Contains("APPROVED", StringComparison.OrdinalIgnoreCase) ||
                text.Contains("COMPLETED", StringComparison.OrdinalIgnoreCase))
            {
                return BrushHelper.ResolveThemeBrush("SuccessBrush", FallbackSuccess);
            }
            if (text.Contains("DENIED", StringComparison.OrdinalIgnoreCase) ||
                text.Contains("FAILED", StringComparison.OrdinalIgnoreCase) ||
                text.Contains("ERROR", StringComparison.OrdinalIgnoreCase) ||
                text.Contains("REJECTED", StringComparison.OrdinalIgnoreCase))
            {
                return BrushHelper.ResolveThemeBrush("ErrorBrush", FallbackError);
            }
            if (text.Contains("PENDING", StringComparison.OrdinalIgnoreCase) ||
                text.Contains("APPROVAL", StringComparison.OrdinalIgnoreCase) ||
                text.Contains("WARNING", StringComparison.OrdinalIgnoreCase) ||
                text.Contains("DEGRADED", StringComparison.OrdinalIgnoreCase))
            {
                return BrushHelper.ResolveThemeBrush("WarningBrush", FallbackWarning);
            }
            return BrushHelper.ResolveThemeBrush("TextSecondaryBrush", FallbackMuted);
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Maps resource utilization percentages (&gt;=85% critical, &gt;=70% warning, otherwise healthy) to status brushes.
    /// </summary>
    public class ValueToPercentageBrushConverter : IValueConverter
    {
        private static readonly Brush FallbackRed = BrushHelper.CreateFrozen(239, 68, 68);
        private static readonly Brush FallbackAmber = BrushHelper.CreateFrozen(245, 158, 11);
        private static readonly Brush FallbackOk = BrushHelper.CreateFrozen(16, 185, 129);

        public object Convert(object? value, Type targetType, object parameter, CultureInfo culture)
        {
            double val = 0;
            if (value is double d) val = d;
            else if (value != null && double.TryParse(value.ToString(), out double parsed)) val = parsed;

            if (val >= 85) return BrushHelper.ResolveThemeBrush("ErrorBrush", FallbackRed);
            if (val >= 70) return BrushHelper.ResolveThemeBrush("WarningBrush", FallbackAmber);
            return BrushHelper.ResolveThemeBrush("SuccessBrush", FallbackOk);
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Case-insensitively compares the bound value's string representation against <c>parameter</c> to return a bool.
    /// </summary>
    public class EqualityToBoolConverter : IValueConverter
    {
        public bool Invert { get; set; } = false;

        public object Convert(object? value, Type targetType, object? parameter, CultureInfo culture)
        {
            string valStr = value?.ToString() ?? string.Empty;
            string paramStr = parameter?.ToString() ?? string.Empty;
            bool match = string.Equals(valStr, paramStr, StringComparison.OrdinalIgnoreCase);
            if (Invert) match = !match;
            return match;
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Case-insensitively compares the bound value against <c>parameter</c> to toggle element visibility.
    /// </summary>
    public class EqualityToVisibilityConverter : IValueConverter
    {
        public bool Invert { get; set; } = false;

        public object Convert(object? value, Type targetType, object? parameter, CultureInfo culture)
        {
            string valStr = value?.ToString() ?? string.Empty;
            string paramStr = parameter?.ToString() ?? string.Empty;
            bool match = string.Equals(valStr, paramStr, StringComparison.OrdinalIgnoreCase);
            if (Invert) match = !match;
            return match ? Visibility.Visible : Visibility.Collapsed;
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Compares a numeric count against a target integer parameter (default 0) to control empty-state visibility.
    /// </summary>
    public class CountToVisibilityConverter : IValueConverter
    {
        public bool Invert { get; set; } = false;

        public object Convert(object? value, Type targetType, object? parameter, CultureInfo culture)
        {
            int count = 0;
            if (value is int i) count = i;
            else if (value != null && int.TryParse(value.ToString(), out int parsed)) count = parsed;

            int target = 0;
            if (parameter != null && int.TryParse(parameter.ToString(), out int pTarget)) target = pTarget;

            bool isMatch = count == target;
            if (Invert) isMatch = !isMatch;
            return isMatch ? Visibility.Visible : Visibility.Collapsed;
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Maps sidebar collapse state to <see cref="CollapsedWidth"/> or <see cref="ExpandedWidth"/>.
    /// </summary>
    public class BoolToSidebarWidthConverter : IValueConverter
    {
        public double ExpandedWidth { get; set; } = 236;
        public double CollapsedWidth { get; set; } = 64;

        public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        {
            bool collapsed = value is bool b && b;
            return collapsed ? CollapsedWidth : ExpandedWidth;
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }

    /// <summary>
    /// Resolves a vector geometry resource key from Application resources, falling back to <c>GeometryCommand</c>.
    /// </summary>
    public class ResourceKeyToGeometryConverter : IValueConverter
    {
        public object? Convert(object? value, Type targetType, object? parameter, CultureInfo culture)
        {
            if (value is string key && Application.Current?.TryFindResource(key) is Geometry geom)
                return geom;
            return Application.Current?.TryFindResource("GeometryCommand") as Geometry;
        }

        public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => throw new NotImplementedException();
    }
}
