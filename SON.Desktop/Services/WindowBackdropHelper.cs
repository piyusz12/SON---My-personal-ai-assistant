// SON.Desktop/Services/WindowBackdropHelper.cs — Native Windows 11 Liquid Glass & Backdrop Blur
//
// Architectural role in SON.Desktop:
//   - Wraps Win32 DWM (`dwmapi.dll`) and `SetWindowCompositionAttribute` (`user32.dll`) P/Invoke calls to give
//     SON windows Windows 11 rounded corners, Mica/Acrylic backdrops, and theme-matched DWM dark/light frames.
using System;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Provides hardware-accelerated Windows 11 / Windows 10 Acrylic & Backdrop Blur
    /// allowing SON windows to react like genuine liquid glass with other running applications.
    /// </summary>
    public static class WindowBackdropHelper
    {
        [DllImport("user32.dll")]
        private static extern int SetWindowCompositionAttribute(IntPtr hwnd, ref WindowCompositionAttributeData data);

        [DllImport("dwmapi.dll")]
        private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int attrValue, int attrSize);

        [DllImport("dwmapi.dll")]
        private static extern int DwmExtendFrameIntoClientArea(IntPtr hwnd, ref MARGINS pMarInset);

        [StructLayout(LayoutKind.Sequential)]
        private struct MARGINS
        {
            public int cxLeftWidth;
            public int cxRightWidth;
            public int cyTopHeight;
            public int cyBottomHeight;
        }

        private enum AccentState
        {
            ACCENT_DISABLED = 0,
            ACCENT_ENABLE_GRADIENT = 1,
            ACCENT_ENABLE_TRANSPARENTGRADIENT = 2,
            ACCENT_ENABLE_BLURBEHIND = 3,
            ACCENT_ENABLE_ACRYLICBLURBEHIND = 4,
            ACCENT_ENABLE_HOSTBACKDROP = 5,
            ACCENT_INVALID_STATE = 6
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct AccentPolicy
        {
            public AccentState AccentState;
            public int AccentFlags;
            public int GradientColor; // 0xAABBGGRR
            public int AnimationId;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct WindowCompositionAttributeData
        {
            public WindowCompositionAttribute Attribute;
            public IntPtr Data;
            public int SizeOfData;
        }

        private enum WindowCompositionAttribute
        {
            WCA_ACCENT_POLICY = 19
        }

        private const int DWMWA_USE_IMMERSIVE_DARK_MODE = 20;
        private const int DWMWA_WINDOW_CORNER_PREFERENCE = 33;
        private const int DWMWA_BORDER_COLOR = 34;
        private const int DWMWA_SYSTEMBACKDROP_TYPE = 38;
        private const int DWMSBT_AUTO = 0;
        private const int DWMSBT_NONE = 1;
        private const int DWMSBT_MAINWINDOW = 2;       // Mica
        private const int DWMSBT_TRANSIENTWINDOW = 3;   // Acrylic
        private const int DWMSBT_TABBEDWINDOW = 4;      // Mica Alt
        private const int DWMWCP_ROUND = 2;

        private static bool SupportsWin11SystemBackdrop => Environment.OSVersion.Version.Build >= 22621;

        /// <summary>
        /// Configures Windows 11 rounded corners, native dark/light DWM frame parity,
        /// subtle specular chrome border tint, and real-time Acrylic liquid glass backdrop.
        /// </summary>
        public static void ApplyModernWindowFrame(Window window, bool isDarkMode)
        {
            try
            {
                var hwnd = new WindowInteropHelper(window).EnsureHandle();
                if (hwnd == IntPtr.Zero) return;

                int darkMode = isDarkMode ? 1 : 0;
                DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, ref darkMode, sizeof(int));

                int corners = DWMWCP_ROUND;
                DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, ref corners, sizeof(int));

                int borderColor = isDarkMode ? 0x00524234 : 0x00E8E2DC; // 0x00BBGGRR subtle specular rim
                DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, ref borderColor, sizeof(int));

                var margins = new MARGINS { cxLeftWidth = -1, cxRightWidth = -1, cyTopHeight = -1, cyBottomHeight = -1 };
                DwmExtendFrameIntoClientArea(hwnd, ref margins);

                int backdrop = DWMSBT_TRANSIENTWINDOW; // Real-time Windows 11 Acrylic frost
                int hr = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, ref backdrop, sizeof(int));
                if (hr != 0)
                {
                    int fallback = DWMSBT_TABBEDWINDOW;
                    DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, ref fallback, sizeof(int));
                }

                if (!SupportsWin11SystemBackdrop)
                {
                    SetAcrylicAccent(hwnd, isDarkMode ? 0x990A101E : 0xCCF2F6FC);
                }
            }
            catch
            {
                // Graceful fallback on Windows 10 or headless runners
            }
        }

        /// <summary>
        /// Applies theme-matched Apple Liquid Glass acrylic blur-behind to floating/minimized windows
        /// so wallpaper and windows underneath gently refract through the frosted shell.
        /// </summary>
        public static void ApplyLiquidGlassBackdrop(Window window, bool isDarkMode)
        {
            uint tintColor = isDarkMode ? 0x660A1224u : 0x8AF6FAFFu;
            ApplyLiquidGlassBackdrop(window, tintColor, isDarkMode);
        }

        /// <summary>
        /// Applies genuine liquid glass acrylic blur-behind to the window,
        /// blurring other applications behind it in real time.
        /// </summary>
        /// <param name="window">Target WPF Window</param>
        /// <param name="tintColor">0xAABBGGRR hex color for the subtle liquid tint fallback on pre-Win11 22H2 builds</param>
        public static void ApplyLiquidGlassBackdrop(Window window, uint tintColor = 0x33080D1A)
        {
            ApplyLiquidGlassBackdrop(window, tintColor, isDarkMode: true);
        }

        private static void ApplyLiquidGlassBackdrop(Window window, uint tintColor, bool isDarkMode)
        {
            try
            {
                var hwnd = new WindowInteropHelper(window).EnsureHandle();
                if (hwnd == IntPtr.Zero) return;

                int darkMode = isDarkMode ? 1 : 0;
                DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, ref darkMode, sizeof(int));

                int corners = DWMWCP_ROUND;
                DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, ref corners, sizeof(int));

                int borderColor = isDarkMode ? 0x006A5748 : 0x00FFFFFF; // Delicate glass rim
                DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, ref borderColor, sizeof(int));

                // 1. Extend DWM frame across full client area
                var margins = new MARGINS { cxLeftWidth = -1, cxRightWidth = -1, cyTopHeight = -1, cyBottomHeight = -1 };
                DwmExtendFrameIntoClientArea(hwnd, ref margins);

                // 2. Windows 11 22H2+ native Acrylic system backdrop (zero layered-window drag lag)
                int backdrop = DWMSBT_TRANSIENTWINDOW;
                int hr = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, ref backdrop, sizeof(int));

                // 3. Fallback to SetWindowCompositionAttribute only on earlier Windows builds or when unsupported
                if (!SupportsWin11SystemBackdrop || hr != 0)
                {
                    SetAcrylicAccent(hwnd, tintColor);
                }
            }
            catch
            {
                // Graceful fallback for non-DWM or restricted sandbox environments
            }
        }

        /// <summary>
        /// Configures <c>ACCENT_ENABLE_ACRYLICBLURBEHIND</c> via <c>SetWindowCompositionAttribute</c>,
        /// falling back to standard blur-behind on older Windows builds.
        /// </summary>
        private static void SetAcrylicAccent(IntPtr hwnd, uint tintColor)
        {
            var accent = new AccentPolicy
            {
                AccentState = AccentState.ACCENT_ENABLE_ACRYLICBLURBEHIND,
                AccentFlags = 2, // 2 = draw all borders with blur
                GradientColor = (int)tintColor
            };

            int accentSize = Marshal.SizeOf(accent);
            IntPtr accentPtr = Marshal.AllocHGlobal(accentSize);
            try
            {
                Marshal.StructureToPtr(accent, accentPtr, false);
                var data = new WindowCompositionAttributeData
                {
                    Attribute = WindowCompositionAttribute.WCA_ACCENT_POLICY,
                    Data = accentPtr,
                    SizeOfData = accentSize
                };
                int res = SetWindowCompositionAttribute(hwnd, ref data);
                if (res != 1)
                {
                    // Fallback to standard blur behind if acrylic is unsupported
                    accent.AccentState = AccentState.ACCENT_ENABLE_BLURBEHIND;
                    accent.GradientColor = 0;
                    Marshal.StructureToPtr(accent, accentPtr, false);
                    SetWindowCompositionAttribute(hwnd, ref data);
                }
            }
            finally
            {
                Marshal.FreeHGlobal(accentPtr);
            }
        }
    }
}
