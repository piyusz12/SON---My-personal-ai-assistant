// SON.Desktop/Converters/SonProps.cs — Reusable Attached Properties for Navigation & Accessible UI
//
// Architectural role in SON.Desktop:
//   - Defines WPF attached DependencyProperties used by shared control templates (sidebar rail buttons,
//     badge pills, and input placeholders) so XAML styles stay decoupled from specific ViewModels.
using System.Windows;
using System.Windows.Media;
using SON.Desktop.Services;

namespace SON.Desktop.Converters
{
    /// <summary>
    /// Attached dependency properties for SON navigation chrome, notification badges, and text placeholders.
    /// </summary>
    public static class SonProps
    {
        /// <summary>Vector icon geometry rendered inside sidebar and toolbar buttons.</summary>
        public static readonly DependencyProperty IconProperty =
            DependencyProperty.RegisterAttached(
                "Icon",
                typeof(Geometry),
                typeof(SonProps),
                new PropertyMetadata(null));

        public static void SetIcon(DependencyObject element, Geometry? value) => element.SetValue(IconProperty, value);
        public static Geometry? GetIcon(DependencyObject element) => (Geometry?)element.GetValue(IconProperty);

        /// <summary>Target <see cref="NavigationPage"/> associated with a navigation button.</summary>
        public static readonly DependencyProperty NavPageProperty =
            DependencyProperty.RegisterAttached(
                "NavPage",
                typeof(NavigationPage),
                typeof(SonProps),
                new PropertyMetadata(NavigationPage.Home));

        public static void SetNavPage(DependencyObject element, NavigationPage value) => element.SetValue(NavPageProperty, value);
        public static NavigationPage GetNavPage(DependencyObject element) => (NavigationPage)element.GetValue(NavPageProperty);

        /// <summary>Indicates whether the attached navigation item is currently active.</summary>
        public static readonly DependencyProperty IsNavSelectedProperty =
            DependencyProperty.RegisterAttached(
                "IsNavSelected",
                typeof(bool),
                typeof(SonProps),
                new PropertyMetadata(false));

        public static void SetIsNavSelected(DependencyObject element, bool value) => element.SetValue(IsNavSelectedProperty, value);
        public static bool GetIsNavSelected(DependencyObject element) => (bool)element.GetValue(IsNavSelectedProperty);

        /// <summary>Numeric counter displayed on navigation or drawer badge pills.</summary>
        public static readonly DependencyProperty BadgeCountProperty =
            DependencyProperty.RegisterAttached(
                "BadgeCount",
                typeof(int),
                typeof(SonProps),
                new PropertyMetadata(0));

        public static void SetBadgeCount(DependencyObject element, int value) => element.SetValue(BadgeCountProperty, value);
        public static int GetBadgeCount(DependencyObject element) => (int)element.GetValue(BadgeCountProperty);

        /// <summary>Hint text rendered when an attached text input control is empty.</summary>
        public static readonly DependencyProperty PlaceholderProperty =
            DependencyProperty.RegisterAttached(
                "Placeholder",
                typeof(string),
                typeof(SonProps),
                new PropertyMetadata(string.Empty));

        public static void SetPlaceholder(DependencyObject element, string value) => element.SetValue(PlaceholderProperty, value);
        public static string GetPlaceholder(DependencyObject element) => (string)element.GetValue(PlaceholderProperty);
    }
}
