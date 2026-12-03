// SON.Desktop/Converters/SonProps.cs — Reusable Attached Properties for Navigation & Accessible UI
using System.Windows;
using System.Windows.Media;
using SON.Desktop.Services;

namespace SON.Desktop.Converters
{
    public static class SonProps
    {
        public static readonly DependencyProperty IconProperty =
            DependencyProperty.RegisterAttached(
                "Icon",
                typeof(Geometry),
                typeof(SonProps),
                new PropertyMetadata(null));

        public static void SetIcon(DependencyObject element, Geometry? value) => element.SetValue(IconProperty, value);
        public static Geometry? GetIcon(DependencyObject element) => (Geometry?)element.GetValue(IconProperty);

        public static readonly DependencyProperty NavPageProperty =
            DependencyProperty.RegisterAttached(
                "NavPage",
                typeof(NavigationPage),
                typeof(SonProps),
                new PropertyMetadata(NavigationPage.Home));

        public static void SetNavPage(DependencyObject element, NavigationPage value) => element.SetValue(NavPageProperty, value);
        public static NavigationPage GetNavPage(DependencyObject element) => (NavigationPage)element.GetValue(NavPageProperty);

        public static readonly DependencyProperty IsNavSelectedProperty =
            DependencyProperty.RegisterAttached(
                "IsNavSelected",
                typeof(bool),
                typeof(SonProps),
                new PropertyMetadata(false));

        public static void SetIsNavSelected(DependencyObject element, bool value) => element.SetValue(IsNavSelectedProperty, value);
        public static bool GetIsNavSelected(DependencyObject element) => (bool)element.GetValue(IsNavSelectedProperty);

        public static readonly DependencyProperty BadgeCountProperty =
            DependencyProperty.RegisterAttached(
                "BadgeCount",
                typeof(int),
                typeof(SonProps),
                new PropertyMetadata(0));

        public static void SetBadgeCount(DependencyObject element, int value) => element.SetValue(BadgeCountProperty, value);
        public static int GetBadgeCount(DependencyObject element) => (int)element.GetValue(BadgeCountProperty);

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
