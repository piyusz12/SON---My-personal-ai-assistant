// SON.Desktop/Services/ThemeService.cs — Runtime Obsidian/Porcelain/System Theme, Dynamic Accent & Typography Manager
//
// Architectural role in SON.Desktop:
//   - Persists visual preferences (`Theme`, `AccentColorName`, `CustomAccentHex`, `ReducedMotion`,
//     `FontScale`, `SidebarCollapsed`) in `app_settings.json` (frontend-owned configuration).
//   - Hot-swaps `Tokens.Dark.xaml` / `Tokens.Light.xaml` in Application.Current.Resources (supporting
//     `Obsidian Dark`, `Porcelain Light`, and `System Default`), applies contrast-validated dynamic accent
//     color palettes live without restarting, and scales dynamic typography tokens.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Windows;
using System.Windows.Media;
using Microsoft.Win32;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Curated accent option descriptor for swatch pickers and theme contrast calculation.
    /// </summary>
    public sealed record AccentPresetOption(string Name, string Hex, string Subtitle);

    /// <summary>
    /// Manages theme tokens, dynamic accent colors, typography scaling, reduced-motion accessibility,
    /// and persisted shell layout state.
    /// </summary>
    public interface IThemeService
    {
        string CurrentTheme { get; }
        string ThemePreference { get; }
        string CurrentAccent { get; }
        string CustomAccentHex { get; }
        string EffectiveAccentHex { get; }
        bool ReducedMotion { get; }
        string FontScale { get; }
        bool SidebarCollapsed { get; }
        IReadOnlyList<string> AvailableThemes { get; }
        IReadOnlyList<AccentPresetOption> AvailableAccents { get; }
        IReadOnlyList<string> AvailableFontScales { get; }

        event EventHandler? PreferencesChanged;

        void ApplySavedPreferences();
        void SetTheme(string themeName);
        void SetAccent(string accentName, string? customHex = null);
        void SetReducedMotion(bool enabled);
        void SetFontScale(string fontScale);
        void SetSidebarCollapsed(bool collapsed);
    }

    /// <summary>
    /// Disk-backed <see cref="IThemeService"/> implementation applying runtime WPF resource dictionary swaps
    /// and contrast-safe dynamic accent palette calculations.
    /// </summary>
    public class ThemeService : IThemeService
    {
        public const string DarkThemeName = "Obsidian Dark";
        public const string LightThemeName = "Porcelain Light";
        public const string SystemThemeName = "System Default";
        public const string CustomAccentName = "Custom";

        private static readonly AccentPresetOption[] AccentCatalog =
        {
            new("SON Teal", "#35D6C4", "Signature balanced teal"),
            new("Electric Blue", "#2867E8", "Crisp Windows primary blue"),
            new("Violet", "#8B7CFF", "Reflective studio violet"),
            new("Indigo", "#5B6DF5", "Focused editorial indigo"),
            new("Emerald", "#22C58B", "Fresh botanical green"),
            new("Amber", "#E59B2E", "Warm focused gold"),
            new("Rose", "#E85D75", "Expressive coral rose"),
            new(CustomAccentName, "#35D6C4", "User-selected hex color"),
        };

        private readonly string _settingsPath;
        private string _themePreference = DarkThemeName;
        private string _currentTheme = DarkThemeName;
        private string _currentAccent = "SON Teal";
        private string _customAccentHex = "#35D6C4";
        private bool _reducedMotion;
        private string _fontScale = "Standard";
        private bool _sidebarCollapsed;

        public IReadOnlyList<string> AvailableThemes { get; } = new[]
        {
            DarkThemeName,
            LightThemeName,
            SystemThemeName,
        };

        public IReadOnlyList<AccentPresetOption> AvailableAccents => AccentCatalog;

        public IReadOnlyList<string> AvailableFontScales { get; } = new[]
        {
            "Compact",
            "Standard",
            "Comfortable",
        };

        public string CurrentTheme => _currentTheme;
        public string ThemePreference => _themePreference;
        public string CurrentAccent => _currentAccent;
        public string CustomAccentHex => _customAccentHex;
        public string EffectiveAccentHex => ResolveEffectiveAccentHex(_currentAccent, _customAccentHex, _currentTheme);
        public bool ReducedMotion => _reducedMotion;
        public string FontScale => _fontScale;
        public bool SidebarCollapsed => _sidebarCollapsed;

        public event EventHandler? PreferencesChanged;

        public ThemeService(string? settingsPath = null)
        {
            _settingsPath = settingsPath ?? Path.Combine(SonPaths.DataDirectory, "app_settings.json");
            LoadFromDisk();
            _currentTheme = ResolveEffectiveTheme(_themePreference);
        }

        public static string NormalizeThemePreference(string? raw)
        {
            if (string.IsNullOrWhiteSpace(raw)) return DarkThemeName;
            if (raw.Contains("System", StringComparison.OrdinalIgnoreCase))
                return SystemThemeName;
            if (raw.Contains("Light", StringComparison.OrdinalIgnoreCase) ||
                raw.Contains("Porcelain", StringComparison.OrdinalIgnoreCase))
            {
                return LightThemeName;
            }
            return DarkThemeName;
        }

        public static string ResolveEffectiveTheme(string? preference)
        {
            string norm = NormalizeThemePreference(preference);
            if (norm != SystemThemeName) return norm;

            try
            {
                using var key = Registry.CurrentUser.OpenSubKey(
                    @"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
                if (key?.GetValue("AppsUseLightTheme") is int v)
                {
                    return v == 0 ? DarkThemeName : LightThemeName;
                }
            }
            catch
            {
                // Fallback safely when running in restricted containers/tests.
            }

            return DarkThemeName;
        }

        public static string NormalizeAccentName(string? raw)
        {
            if (string.IsNullOrWhiteSpace(raw)) return "SON Teal";
            var hit = AccentCatalog.FirstOrDefault(a =>
                a.Name.Equals(raw.Trim(), StringComparison.OrdinalIgnoreCase));
            return hit?.Name ?? "SON Teal";
        }

        public static bool TryParseHexColor(string? raw, out Color color)
        {
            color = default;
            if (string.IsNullOrWhiteSpace(raw)) return false;
            string s = raw.Trim().TrimStart('#');
            if (s.Length == 6)
            {
                if (byte.TryParse(s[0..2], NumberStyles.HexNumber, CultureInfo.InvariantCulture, out byte r) &&
                    byte.TryParse(s[2..4], NumberStyles.HexNumber, CultureInfo.InvariantCulture, out byte g) &&
                    byte.TryParse(s[4..6], NumberStyles.HexNumber, CultureInfo.InvariantCulture, out byte b))
                {
                    color = Color.FromRgb(r, g, b);
                    return true;
                }
            }
            return false;
        }

        public static string ResolveEffectiveAccentHex(string? accentName, string? customHex, string? effectiveTheme = null)
        {
            string norm = NormalizeAccentName(accentName);
            if (norm == CustomAccentName && TryParseHexColor(customHex, out Color parsed))
            {
                return $"#{parsed.R:X2}{parsed.G:X2}{parsed.B:X2}";
            }

            // In Porcelain Light with default SON Teal unselected, keep Electric Blue default when explicitly chosen;
            // otherwise respect the user's explicit accent preset consistently across Light & Dark.
            var hit = AccentCatalog.FirstOrDefault(a => a.Name == norm);
            return hit?.Hex ?? "#35D6C4";
        }

        public static string NormalizeFontScale(string? raw)
        {
            if (string.Equals(raw, "Compact", StringComparison.OrdinalIgnoreCase)) return "Compact";
            if (string.Equals(raw, "Comfortable", StringComparison.OrdinalIgnoreCase)) return "Comfortable";
            return "Standard";
        }

        /// <summary>Applies persisted theme, accent palette, and font scale resources during startup.</summary>
        public void ApplySavedPreferences()
        {
            _currentTheme = ResolveEffectiveTheme(_themePreference);
            ApplyThemeToApplication(_currentTheme);
            ApplyAccentToApplication(_currentTheme, EffectiveAccentHex);
            ApplyFontScaleToApplication(_fontScale);
        }

        public void SetTheme(string themeName)
        {
            _themePreference = NormalizeThemePreference(themeName);
            _currentTheme = ResolveEffectiveTheme(_themePreference);
            ApplyThemeToApplication(_currentTheme);
            ApplyAccentToApplication(_currentTheme, EffectiveAccentHex);
            SaveToDisk();
            PreferencesChanged?.Invoke(this, EventArgs.Empty);
        }

        public void SetAccent(string accentName, string? customHex = null)
        {
            _currentAccent = NormalizeAccentName(accentName);
            if (!string.IsNullOrWhiteSpace(customHex) && TryParseHexColor(customHex, out Color valid))
            {
                _customAccentHex = $"#{valid.R:X2}{valid.G:X2}{valid.B:X2}";
            }
            ApplyAccentToApplication(_currentTheme, EffectiveAccentHex);
            SaveToDisk();
            PreferencesChanged?.Invoke(this, EventArgs.Empty);
        }

        public void SetReducedMotion(bool enabled)
        {
            _reducedMotion = enabled;
            SaveToDisk();
            PreferencesChanged?.Invoke(this, EventArgs.Empty);
        }

        public void SetFontScale(string fontScale)
        {
            string normalized = NormalizeFontScale(fontScale);
            _fontScale = normalized;
            ApplyFontScaleToApplication(normalized);
            SaveToDisk();
            PreferencesChanged?.Invoke(this, EventArgs.Empty);
        }

        public void SetSidebarCollapsed(bool collapsed)
        {
            if (_sidebarCollapsed == collapsed) return;
            _sidebarCollapsed = collapsed;
            SaveToDisk();
        }

        /// <summary>Computes relative luminance per WCAG 2.1 (0.0 black .. 1.0 white).</summary>
        public static double RelativeLuminance(Color c)
        {
            static double Channel(byte v)
            {
                double s = v / 255.0;
                return s <= 0.03928 ? s / 12.92 : Math.Pow((s + 0.055) / 1.055, 2.4);
            }

            return 0.2126 * Channel(c.R) + 0.7152 * Channel(c.G) + 0.0722 * Channel(c.B);
        }

        public static double ContrastRatio(Color a, Color b)
        {
            double l1 = RelativeLuminance(a);
            double l2 = RelativeLuminance(b);
            double hi = Math.Max(l1, l2);
            double lo = Math.Min(l1, l2);
            return (hi + 0.05) / (lo + 0.05);
        }

        public static (Color Accent, Color Hover, Color Pressed, Color Subtle, Color AccentText, Color OnAccent, Color BubbleBg, Color BubbleBorder)
            ComputeAccessibleAccentPalette(Color baseAccent, bool isLightTheme)
        {
            // Ensure button background keeps strong AA contrast with OnAccent (choose #0B1020 vs #FFFFFF)
            Color darkInk = Color.FromRgb(11, 16, 32);
            Color lightInk = Colors.White;
            double contrastWithWhite = ContrastRatio(baseAccent, lightInk);
            double contrastWithDark = ContrastRatio(baseAccent, darkInk);
            Color onAccent = contrastWithWhite >= 4.2 || contrastWithWhite >= contrastWithDark ? lightInk : darkInk;

            // Hover & Pressed shifts tuned per theme
            Color hover = isLightTheme ? AdjustBrightness(baseAccent, -0.08) : AdjustBrightness(baseAccent, 0.12);
            Color pressed = isLightTheme ? AdjustBrightness(baseAccent, -0.18) : AdjustBrightness(baseAccent, -0.14);
            Color subtle = Color.FromArgb(isLightTheme ? (byte)0x18 : (byte)0x24, baseAccent.R, baseAccent.G, baseAccent.B);

            // Guarantee AccentTextBrush reads cleanly (>= 4.5:1) against main surface (#141D2E dark / #FFFFFF light)
            Color surface = isLightTheme ? Color.FromRgb(255, 255, 255) : Color.FromRgb(20, 29, 46);
            Color accentText = baseAccent;
            for (int i = 0; i < 12 && ContrastRatio(accentText, surface) < 4.5; i++)
            {
                accentText = AdjustBrightness(accentText, isLightTheme ? -0.12 : 0.14);
            }

            Color bubbleBg = isLightTheme
                ? AdjustBrightness(baseAccent, -0.05)
                : MixColors(baseAccent, Color.FromRgb(20, 29, 46), 0.34);
            Color bubbleBorder = isLightTheme
                ? AdjustBrightness(baseAccent, -0.18)
                : MixColors(baseAccent, Color.FromRgb(56, 71, 100), 0.52);

            // If user bubble is dark slate in dark mode, white text inside user bubble always has >= 4.5:1 contrast.
            while (!isLightTheme && ContrastRatio(bubbleBg, Colors.White) < 4.8)
            {
                bubbleBg = AdjustBrightness(bubbleBg, -0.12);
            }
            while (isLightTheme && ContrastRatio(bubbleBg, Colors.White) < 4.5)
            {
                bubbleBg = AdjustBrightness(bubbleBg, -0.12);
            }

            return (baseAccent, hover, pressed, subtle, accentText, onAccent, bubbleBg, bubbleBorder);
        }

        private static Color AdjustBrightness(Color c, double delta)
        {
            static byte Clamp(double val) => (byte)Math.Clamp((int)Math.Round(val), 0, 255);
            if (delta >= 0)
            {
                return Color.FromRgb(
                    Clamp(c.R + (255 - c.R) * delta),
                    Clamp(c.G + (255 - c.G) * delta),
                    Clamp(c.B + (255 - c.B) * delta));
            }
            double f = 1.0 + delta;
            return Color.FromRgb(Clamp(c.R * f), Clamp(c.G * f), Clamp(c.B * f));
        }

        private static Color MixColors(Color a, Color b, double weightA)
        {
            double w = Math.Clamp(weightA, 0.0, 1.0);
            return Color.FromRgb(
                (byte)Math.Round(a.R * w + b.R * (1.0 - w)),
                (byte)Math.Round(a.G * w + b.G * (1.0 - w)),
                (byte)Math.Round(a.B * w + b.B * (1.0 - w)));
        }

        private static void RunOnAppDispatcher(Application app, Action action)
        {
            if (app.Dispatcher == null || app.Dispatcher.HasShutdownStarted || app.Dispatcher.HasShutdownFinished)
                return;
            if (app.Dispatcher.CheckAccess())
                action();
            else
                app.Dispatcher.Invoke(action);
        }

        private void ApplyThemeToApplication(string normalizedTheme)
        {
            var app = Application.Current;
            if (app == null) return;

            string targetSource = normalizedTheme == LightThemeName
                ? "pack://application:,,,/SON.Desktop;component/Themes/Tokens.Light.xaml"
                : "pack://application:,,,/SON.Desktop;component/Themes/Tokens.Dark.xaml";

            try
            {
                RunOnAppDispatcher(app, () =>
                {
                    var merged = app.Resources.MergedDictionaries;
                    var existing = merged.FirstOrDefault(d =>
                        d != null && d.Source != null &&
                        (d.Source.OriginalString.Contains("Tokens.Dark.xaml", StringComparison.OrdinalIgnoreCase) ||
                         d.Source.OriginalString.Contains("Tokens.Light.xaml", StringComparison.OrdinalIgnoreCase)));

                    var newDict = new ResourceDictionary
                    {
                        Source = new Uri(targetSource, UriKind.Absolute)
                    };

                    if (existing != null)
                    {
                        int idx = merged.IndexOf(existing);
                        merged[idx] = newDict;
                    }
                    else
                    {
                        merged.Insert(0, newDict);
                    }
                });
            }
            catch
            {
                // Safe fallback under headless test runners without Pack URI registration.
            }
        }

        private static void ApplyAccentToApplication(string normalizedTheme, string accentHex)
        {
            var app = Application.Current;
            if (app == null) return;
            if (!TryParseHexColor(accentHex, out Color baseAccent)) return;

            bool isLight = normalizedTheme == LightThemeName;
            var p = ComputeAccessibleAccentPalette(baseAccent, isLight);

            try
            {
                RunOnAppDispatcher(app, () =>
                {
                    app.Resources["AccentColor"] = p.Accent;
                    app.Resources["AccentHoverColor"] = p.Hover;
                    app.Resources["AccentPressedColor"] = p.Pressed;
                    app.Resources["AccentSubtleColor"] = p.Subtle;
                    app.Resources["AccentTextColor"] = p.AccentText;
                    app.Resources["TextOnAccentColor"] = p.OnAccent;
                    app.Resources["UserBubbleBgColor"] = p.BubbleBg;
                    app.Resources["UserBubbleBorderColor"] = p.BubbleBorder;

                    app.Resources["AccentBrush"] = new SolidColorBrush(p.Accent);
                    app.Resources["AccentHoverBrush"] = new SolidColorBrush(p.Hover);
                    app.Resources["AccentPressedBrush"] = new SolidColorBrush(p.Pressed);
                    app.Resources["AccentSubtleBrush"] = new SolidColorBrush(p.Subtle);
                    app.Resources["AccentTextBrush"] = new SolidColorBrush(p.AccentText);
                    app.Resources["TextOnAccentBrush"] = new SolidColorBrush(p.OnAccent);
                    app.Resources["UserBubbleBgBrush"] = new SolidColorBrush(p.BubbleBg);
                    app.Resources["UserBubbleBorderBrush"] = new SolidColorBrush(p.BubbleBorder);
                    app.Resources["GlassBorderAccentBrush"] = new SolidColorBrush(p.Accent);
                    app.Resources["AccentIndigoBrush"] = new SolidColorBrush(p.Accent);
                    app.Resources["AccentCyanBrush"] = new SolidColorBrush(p.AccentText);

                    app.Resources["AccentPillGradientBrush"] = new LinearGradientBrush(
                        p.Accent,
                        p.Hover,
                        new Point(0, 0),
                        new Point(1, 1));

                    Color secondary = app.Resources["SecondaryAccentColor"] is Color secColor
                        ? secColor
                        : Color.FromRgb(0x8B, 0x7C, 0xFF);
                    var aura = new RadialGradientBrush
                    {
                        Center = new Point(0.5, 0.18),
                        GradientOrigin = new Point(0.5, 0.18),
                        RadiusX = 0.65,
                        RadiusY = 0.55
                    };
                    aura.GradientStops.Add(new GradientStop(Color.FromArgb(isLight ? (byte)0x1F : (byte)0x26, p.Accent.R, p.Accent.G, p.Accent.B), 0.0));
                    aura.GradientStops.Add(new GradientStop(Color.FromArgb(isLight ? (byte)0x14 : (byte)0x16, secondary.R, secondary.G, secondary.B), 0.48));
                    aura.GradientStops.Add(new GradientStop(Color.FromArgb(0x00, isLight ? (byte)0xF5 : (byte)0x09, isLight ? (byte)0xF7 : (byte)0x0E, isLight ? (byte)0xFB : (byte)0x1C), 1.0));
                    app.Resources["GlassHeroAuraBrush"] = aura;
                });
            }
            catch { }
        }

        private void ApplyFontScaleToApplication(string fontScale)
        {
            var app = Application.Current;
            if (app == null) return;

            double mult = fontScale switch
            {
                "Compact" => 0.92,
                "Comfortable" => 1.12,
                _ => 1.0
            };

            try
            {
                RunOnAppDispatcher(app, () =>
                {
                    app.Resources["FontSizePageTitle"] = Math.Round(26.0 * mult, 1);
                    app.Resources["FontSizeSectionTitle"] = Math.Round(18.0 * mult, 1);
                    app.Resources["FontSizeSubHeader"] = Math.Round(11.5 * mult, 1);
                    app.Resources["FontSizeBody"] = Math.Round(14.0 * mult, 1);
                    app.Resources["FontSizeSecondary"] = Math.Round(12.5 * mult, 1);
                    app.Resources["FontSizeLabel"] = Math.Round(11.5 * mult, 1);
                    app.Resources["FontSizeMeta"] = Math.Round(11.0 * mult, 1);
                    app.Resources["FontSizeMetric"] = Math.Round(24.0 * mult, 1);
                    app.Resources["FontSizeCode"] = Math.Round(12.5 * mult, 1);
                });
            }
            catch { }
        }

        private void LoadFromDisk()
        {
            try
            {
                if (!File.Exists(_settingsPath)) return;
                using var doc = JsonDocument.Parse(File.ReadAllText(_settingsPath));
                var root = doc.RootElement;
                if (root.TryGetProperty("Theme", out var th) && th.GetString() is string ts)
                    _themePreference = NormalizeThemePreference(ts);
                if (root.TryGetProperty("AccentColorName", out var ac) && ac.GetString() is string acs)
                    _currentAccent = NormalizeAccentName(acs);
                if (root.TryGetProperty("CustomAccentHex", out var cx) && cx.GetString() is string cxs && TryParseHexColor(cxs, out Color parsed))
                    _customAccentHex = $"#{parsed.R:X2}{parsed.G:X2}{parsed.B:X2}";
                if (root.TryGetProperty("ReducedMotion", out var rm) && (rm.ValueKind == JsonValueKind.True || rm.ValueKind == JsonValueKind.False))
                    _reducedMotion = rm.GetBoolean();
                if (root.TryGetProperty("FontScale", out var fs) && fs.GetString() is string fss)
                    _fontScale = NormalizeFontScale(fss);
                if (root.TryGetProperty("SidebarCollapsed", out var sc) && (sc.ValueKind == JsonValueKind.True || sc.ValueKind == JsonValueKind.False))
                    _sidebarCollapsed = sc.GetBoolean();
            }
            catch { }
        }

        private void SaveToDisk()
        {
            try
            {
                string? dir = Path.GetDirectoryName(_settingsPath);
                if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);

                var dict = new Dictionary<string, object?>();
                if (File.Exists(_settingsPath))
                {
                    try
                    {
                        var existing = JsonSerializer.Deserialize<Dictionary<string, object?>>(File.ReadAllText(_settingsPath));
                        if (existing != null) dict = existing;
                    }
                    catch { }
                }

                dict["Theme"] = _themePreference;
                dict["AccentColorName"] = _currentAccent;
                dict["CustomAccentHex"] = _customAccentHex;
                dict["ReducedMotion"] = _reducedMotion;
                dict["FontScale"] = _fontScale;
                dict["SidebarCollapsed"] = _sidebarCollapsed;

                File.WriteAllText(_settingsPath, JsonSerializer.Serialize(dict, new JsonSerializerOptions { WriteIndented = true }));
            }
            catch { }
        }
    }
}
