// SON.Desktop/Views/LiveOverlayWindow.xaml.cs — Transparent, topmost, click-through multi-monitor
// overlay for SON V7.0 Live Computer Intelligence. Never steals focus or intercepts mouse/keyboard input.

using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.Views
{
    public partial class LiveOverlayWindow : Window
    {
        private const long WsExTransparent = 0x00000020L;
        private const long WsExLayered = 0x00080000L;
        private const long WsExNoActivate = 0x08000000L;
        private const long WsExToolWindow = 0x00000080L;

        private (double ScaleX, double ScaleY) ResolveTargetMonitorDpi(WindowBoundsDto bounds)
        {
            try
            {
                var rect = new NativeWindowMethods.NativeRect
                {
                    Left = bounds.Left,
                    Top = bounds.Top,
                    Right = bounds.Left + Math.Max(1, bounds.Width),
                    Bottom = bounds.Top + Math.Max(1, bounds.Height),
                };
                IntPtr hMon = NativeWindowMethods.MonitorFromRect(ref rect, NativeWindowMethods.MonitorDefaultToNearest);
                if (hMon != IntPtr.Zero && NativeWindowMethods.GetDpiForMonitor(hMon, NativeWindowMethods.MdtEffectiveDpi, out uint dx, out uint dy) == 0 && dx > 0 && dy > 0)
                {
                    return (dx / 96.0, dy / 96.0);
                }
            }
            catch { }
            var dpi = VisualTreeHelper.GetDpi(this);
            return (dpi.DpiScaleX > 0 ? dpi.DpiScaleX : 1.0, dpi.DpiScaleY > 0 ? dpi.DpiScaleY : 1.0);
        }

        public LiveOverlayWindow()
        {
            InitializeComponent();
            SpanVirtualDesktop();
        }

        protected override void OnSourceInitialized(EventArgs e)
        {
            base.OnSourceInitialized(e);
            var hwnd = new WindowInteropHelper(this).Handle;
            if (hwnd != IntPtr.Zero)
            {
                long style = NativeWindowMethods.GetWindowLongPtr64(hwnd, NativeWindowMethods.GwlExStyle).ToInt64();
                style |= WsExTransparent | WsExLayered | WsExNoActivate | WsExToolWindow;
                NativeWindowMethods.SetWindowLongPtr64(hwnd, NativeWindowMethods.GwlExStyle, new IntPtr(style));
            }
            SpanVirtualDesktop();
        }

        private void SpanVirtualDesktop()
        {
            Left = SystemParameters.VirtualScreenLeft;
            Top = SystemParameters.VirtualScreenTop;
            Width = Math.Max(1, SystemParameters.VirtualScreenWidth);
            Height = Math.Max(1, SystemParameters.VirtualScreenHeight);
        }

        /// <summary>
        /// Pure DPI-aware conversion from Win32 window bounds to overlay canvas coordinates.
        /// Set <paramref name="boundsArePhysicalPixels"/> to true when the producer process is Per-Monitor DPI-aware,
        /// or false when Windows virtualizes coordinates into logical DIPs.
        /// </summary>
        public static Rect ComputeOverlayRect(
            WindowBoundsDto bounds,
            double dpiScaleX,
            double dpiScaleY,
            double virtualLeftDip,
            double virtualTopDip,
            bool boundsArePhysicalPixels = true)
        {
            double sx = (boundsArePhysicalPixels && dpiScaleX > 0) ? dpiScaleX : 1.0;
            double sy = (boundsArePhysicalPixels && dpiScaleY > 0) ? dpiScaleY : 1.0;
            double x = (bounds.Left / sx) - virtualLeftDip;
            double y = (bounds.Top / sy) - virtualTopDip;
            double w = Math.Max(0, bounds.Width / sx);
            double h = Math.Max(0, bounds.Height / sy);
            return new Rect(x, y, w, h);
        }

        /// <summary>
        /// Update the transparent click-through overlay from the authoritative backend hint.
        /// Hides instantly if <paramref name="enabled"/> is false or session is inactive.
        /// </summary>
        public void ApplyHint(bool enabled, double opacity, bool captureActive, string sessionState, OverlayHintDto? hint)
        {
            if (!enabled)
            {
                if (IsVisible) Hide();
                return;
            }

            Opacity = Math.Clamp(opacity, 0.15, 1.0);
            SpanVirtualDesktop();
            if (!IsVisible) Show();

            string pillLabel = captureActive
                ? $"SON LIVE · CAPTURING ({sessionState})"
                : $"SON Live · {sessionState}";
            if (hint is { Active: true } && !string.IsNullOrWhiteSpace(hint.Label))
            {
                pillLabel = $"{pillLabel} — {hint.Label}";
            }
            HudText.Text = pillLabel;
            HudPill.Visibility = Visibility.Visible;
            HudPill.Measure(new Size(Width, Height));
            double pillW = HudPill.DesiredSize.Width > 20 ? HudPill.DesiredSize.Width : 280;
            double pillLeft = Math.Max(16, (Width - pillW) / 2.0);
            Canvas.SetLeft(HudPill, pillLeft);
            Canvas.SetTop(HudPill, Math.Max(60, Height - 92));

            if (hint is { Active: true, TargetBounds: not null } && hint.TargetBounds.Width > 4 && hint.TargetBounds.Height > 4)
            {
                var (monScaleX, monScaleY) = ResolveTargetMonitorDpi(hint.TargetBounds);
                var r = ComputeOverlayRect(hint.TargetBounds, monScaleX, monScaleY, Left, Top, boundsArePhysicalPixels: true);
                double x = r.X;
                double y = r.Y;
                double w = r.Width;
                double h = r.Height;

                // Keep badge inside the visible viewport when window sits near the top screen edge.
                TargetBadge.Margin = y < 28 ? new Thickness(8, 8, 0, 0) : new Thickness(6, -24, 0, 0);

                Canvas.SetLeft(TargetRect, x);
                Canvas.SetTop(TargetRect, y);
                TargetRect.Width = w;
                TargetRect.Height = h;
                TargetLabelText.Text = string.IsNullOrWhiteSpace(hint.AppName)
                    ? hint.Label
                    : $"{hint.AppName} · {hint.Label}";
                TargetRect.Visibility = Visibility.Visible;

                Canvas.SetLeft(ClickRing, x + (w / 2.0) - 14);
                Canvas.SetTop(ClickRing, y + (h / 2.0) - 14);
                ClickRing.Visibility = Visibility.Visible;
            }
            else
            {
                TargetRect.Visibility = Visibility.Collapsed;
                ClickRing.Visibility = Visibility.Collapsed;
            }
        }
    }
}
