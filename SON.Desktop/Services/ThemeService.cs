// SON.Desktop/Services/ThemeService.cs — Runtime Light/Dark Theme, Font Scale & Reduced-Motion Manager
//
// Architectural role in SON.Desktop:
//   - Persists visual preferences (`Theme`, `ReducedMotion`, `FontScale`, `SidebarCollapsed`) in `app_settings.json`.
//   - Hot-swaps `Tokens.Dark.xaml` / `Tokens.Light.xaml` in Application.Current.Resources and recalculates
//     dynamic font-size resource tokens, notifying MainWindow to sync DWM window frame colors.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Windows;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Manages theme tokens, typography scaling, reduced-motion accessibility, and persisted shell layout state.
    /// </summary>
    public interface IThemeService
    {
        string CurrentTheme { get; }
        bool ReducedMotion { get; }
        string FontScale { get; }
        bool SidebarCollapsed { get; }
        IReadOnlyList<string> AvailableThemes { get; }
        IReadOnlyList<string> AvailableFontScales { get; }

        event EventHandler? PreferencesChanged;

        void ApplySavedPreferences();
        void SetTheme(string themeName);
        void SetReducedMotion(bool enabled);
        void SetFontScale(string fontScale);
        void SetSidebarCollapsed(bool collapsed);
    }

    /// <summary>
    /// Disk-backed <see cref="IThemeService"/> implementation applying runtime WPF resource dictionary swaps.
    /// </summary>
    public class ThemeService : IThemeService
    {
        private const string DarkThemeName = "Obsidian Dark";
        private const string LightThemeName = "Porcelain Light";

        private readonly string _settingsPath;
        private string _currentTheme = DarkThemeName;
        private bool _reducedMotion;
        private string _fontScale = "Standard";
        private bool _sidebarCollapsed;

        public IReadOnlyList<string> AvailableThemes { get; } = new[]
        {
            DarkThemeName,
            LightThemeName,
        };

        public IReadOnlyList<string> AvailableFontScales { get; } = new[]
        {
            "Compact",
            "Standard",
            "Comfortable",
        };

        public string CurrentTheme => _currentTheme;
        public bool ReducedMotion => _reducedMotion;
        public string FontScale => _fontScale;
        public bool SidebarCollapsed => _sidebarCollapsed;

        public event EventHandler? PreferencesChanged;

        public ThemeService(string? settingsPath = null)
        {
            _settingsPath = settingsPath ?? Path.Combine(SonPaths.DataDirectory, "app_settings.json");
            LoadFromDisk();
        }

        public static string NormalizeThemeName(string? raw)
        {
            if (string.IsNullOrWhiteSpace(raw)) return DarkThemeName;
            if (raw.Contains("Light", StringComparison.OrdinalIgnoreCase) ||
                raw.Contains("Porcelain", StringComparison.OrdinalIgnoreCase))
            {
                return LightThemeName;
            }
            return DarkThemeName;
        }

        public static string NormalizeFontScale(string? raw)
        {
            if (string.Equals(raw, "Compact", StringComparison.OrdinalIgnoreCase)) return "Compact";
            if (string.Equals(raw, "Comfortable", StringComparison.OrdinalIgnoreCase)) return "Comfortable";
            return "Standard";
        }

        /// <summary>Applies persisted theme and font scale resources during application startup.</summary>
        public void ApplySavedPreferences()
        {
            ApplyThemeToApplication(_currentTheme);
            ApplyFontScaleToApplication(_fontScale);
        }

        public void SetTheme(string themeName)
        {
            string normalized = NormalizeThemeName(themeName);
            _currentTheme = normalized;
            ApplyThemeToApplication(normalized);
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

        /// <summary>Replaces the active token ResourceDictionary in <c>Application.Current.Resources</c>.</summary>
        private void ApplyThemeToApplication(string normalizedTheme)
        {
            var app = Application.Current;
            if (app == null) return;

            string targetSource = normalizedTheme == LightThemeName
                ? "pack://application:,,,/SON.Desktop;component/Themes/Tokens.Light.xaml"
                : "pack://application:,,,/SON.Desktop;component/Themes/Tokens.Dark.xaml";

            try
            {
                var merged = app.Resources.MergedDictionaries;
                var existing = merged.FirstOrDefault(d =>
                    d.Source != null &&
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
            }
            catch
            {
                // Safe fallback under headless test runners without Pack URI registration.
            }
        }

        /// <summary>Scales dynamic typography resource values (<c>FontSizePageTitle</c>, etc.) based on user preference.</summary>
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
                app.Resources["FontSizePageTitle"] = Math.Round(22.0 * mult, 1);
                app.Resources["FontSizeSectionTitle"] = Math.Round(15.0 * mult, 1);
                app.Resources["FontSizeSubHeader"] = Math.Round(11.0 * mult, 1);
                app.Resources["FontSizeBody"] = Math.Round(13.5 * mult, 1);
                app.Resources["FontSizeSecondary"] = Math.Round(12.5 * mult, 1);
                app.Resources["FontSizeLabel"] = Math.Round(12.0 * mult, 1);
                app.Resources["FontSizeMeta"] = Math.Round(11.0 * mult, 1);
                app.Resources["FontSizeMetric"] = Math.Round(22.0 * mult, 1);
                app.Resources["FontSizeCode"] = Math.Round(12.0 * mult, 1);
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
                    _currentTheme = NormalizeThemeName(ts);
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

                dict["Theme"] = _currentTheme;
                dict["ReducedMotion"] = _reducedMotion;
                dict["FontScale"] = _fontScale;
                dict["SidebarCollapsed"] = _sidebarCollapsed;

                File.WriteAllText(_settingsPath, JsonSerializer.Serialize(dict, new JsonSerializerOptions { WriteIndented = true }));
            }
            catch { }
        }
    }
}
