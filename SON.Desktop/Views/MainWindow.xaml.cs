// SON.Desktop/Views/MainWindow.xaml.cs — Native Windows 11 App Shell Lifecycle & Shortcuts
//
// Architectural role in SON.Desktop:
//   - Acts as the primary WPF chrome-less host window bound to MainWindowViewModel.
//   - Bridges Win32 windowing (WM_NCHITTEST for Windows 11 snap layouts, DWM dark/light frame & backdrop syncing)
//     with MVVM state (sidebar collapse width animation, workspace page transitions, and responsive context-panel collapse).
//   - Coordinates minimize-to-MiniCompanionWindow, taskbar minimize, and system tray close/restore lifecycle.
//   - Handles global keyboard shortcuts (Ctrl+K command palette, Ctrl+1..0 navigation, F5 reconnect, Esc dismiss).
using System;
using System.ComponentModel;
using System.Windows;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media.Animation;
using Microsoft.Extensions.DependencyInjection;
using SON.Desktop.Services;

namespace SON.Desktop.Views
{
    /// <summary>
    /// Primary application shell window hosting navigation chrome, page transitions,
    /// Win32 snap-layout hit testing, tray lifecycle hooks, and keyboard shortcuts.
    /// </summary>
    public partial class MainWindow : Window
    {
        private MiniCompanionWindow? _miniWindow;
        private HwndSource? _hwndSource;
        private bool _isTaskbarMinimized = false;
        private TrayService? _trayService;
        private IThemeService? _themeService;
        private ViewModels.MainWindowViewModel? _boundVm;

        private const int WM_NCHITTEST = 0x0084;
        private const int HTMAXBUTTON = 9;

        private static string LogsDirectory => SonPaths.LogsDirectory;

        /// <summary>
        /// Appends a timestamped shell lifecycle entry to <c>app_lifecycle.log</c>.
        /// </summary>
        private static void SafeLogLifecycle(string message)
        {
            try
            {
                System.IO.Directory.CreateDirectory(LogsDirectory);
                System.IO.File.AppendAllText(System.IO.Path.Combine(LogsDirectory, "app_lifecycle.log"), $"[{DateTime.Now}] {message}\n");
            }
            catch { }
        }

        /// <summary>
        /// Initializes the window and wires Loaded/Closing/Closed lifecycle hooks for tray persistence and cleanup.
        /// </summary>
        public MainWindow()
        {
            InitializeComponent();
            Loaded += (_, _) =>
            {
                SafeLogLifecycle("MainWindow.Loaded");
                HookDynamicShellObservers();
            };
            Closing += (_, e) =>
            {
                SafeLogLifecycle($"MainWindow.Closing (Cancel: {e.Cancel})");
                // Intercept user close when background tray mode is enabled unless an explicit exit was requested.
                if (_trayService != null && _trayService.ContinueRunningInTray && !_trayService.IsExitRequested)
                {
                    e.Cancel = true;
                    Hide();
                    _ = App.Services?.GetService<IIpcClient>()?.SetRuntimePostureAsync("ui_closed_tray_resident_background_active");
                    _trayService.ShowNotification("SON Desktop", "Continuing in system tray so scheduled routines keep running.");
                }
            };
            Closed += (_, _) =>
            {
                SafeLogLifecycle("MainWindow.Closed");
                _hwndSource?.RemoveHook(WndProc);
                UnhookDynamicShellObservers();
                if (ReferenceEquals(Application.Current?.MainWindow, this))
                {
                    Application.Current.Shutdown();
                }
            };
        }

        /// <summary>
        /// Subscribes to MainWindowViewModel and IThemeService change events to drive view-level animations and DWM frame updates.
        /// </summary>
        private void HookDynamicShellObservers()
        {
            if (DataContext is ViewModels.MainWindowViewModel vm && !ReferenceEquals(_boundVm, vm))
            {
                if (_boundVm != null) _boundVm.PropertyChanged -= MainVm_PropertyChanged;
                _boundVm = vm;
                _boundVm.PropertyChanged += MainVm_PropertyChanged;
            }

            if (_themeService == null)
            {
                try { _themeService = App.Services?.GetService<IThemeService>(); } catch { }
                if (_themeService != null)
                {
                    _themeService.PreferencesChanged += ThemeService_PreferencesChanged;
                    SyncNativeWindowFrame();
                }
            }
        }

        /// <summary>
        /// Detaches ViewModel and theme observers on close to avoid memory leaks.
        /// </summary>
        private void UnhookDynamicShellObservers()
        {
            if (_boundVm != null)
            {
                _boundVm.PropertyChanged -= MainVm_PropertyChanged;
                _boundVm = null;
            }
            if (_themeService != null)
            {
                _themeService.PreferencesChanged -= ThemeService_PreferencesChanged;
            }
        }

        private void ThemeService_PreferencesChanged(object? sender, EventArgs e) =>
            Dispatcher.BeginInvoke(SyncNativeWindowFrame);

        /// <summary>
        /// Synchronizes the native Windows 11 titlebar/backdrop mode with the active SON theme.
        /// </summary>
        private void SyncNativeWindowFrame()
        {
            bool isDark = _themeService?.CurrentTheme == null ||
                          !_themeService.CurrentTheme.Contains("Light", StringComparison.OrdinalIgnoreCase);
            WindowBackdropHelper.ApplyModernWindowFrame(this, isDark);
            _miniWindow?.SyncGlassTheme();
        }

        private void MainVm_PropertyChanged(object? sender, PropertyChangedEventArgs e)
        {
            if (e.PropertyName == nameof(ViewModels.MainWindowViewModel.ActivePage))
            {
                Dispatcher.BeginInvoke(PlayWorkspaceTransition);
            }
            else if (e.PropertyName == nameof(ViewModels.MainWindowViewModel.IsSidebarCollapsed) &&
                     DataContext is ViewModels.MainWindowViewModel vm)
            {
                Dispatcher.BeginInvoke(() => AnimateSidebarWidth(vm.IsSidebarCollapsed));
            }
        }

        /// <summary>
        /// Runs a subtle fade-and-slide entrance animation when switching workspace pages (honoring ReducedMotion).
        /// </summary>
        private void PlayWorkspaceTransition()
        {
            if (_themeService?.ReducedMotion == true)
            {
                WorkspaceContentHost.BeginAnimation(OpacityProperty, null);
                WorkspaceSlideTransform.BeginAnimation(System.Windows.Media.TranslateTransform.YProperty, null);
                WorkspaceContentHost.Opacity = 1.0;
                WorkspaceSlideTransform.Y = 0;
                return;
            }

            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            var fade = new DoubleAnimation(0.55, 1.0, TimeSpan.FromMilliseconds(140))
            {
                EasingFunction = ease,
                FillBehavior = FillBehavior.Stop
            };
            var slide = new DoubleAnimation(8, 0, TimeSpan.FromMilliseconds(160))
            {
                EasingFunction = ease,
                FillBehavior = FillBehavior.Stop
            };
            Timeline.SetDesiredFrameRate(fade, 60);
            Timeline.SetDesiredFrameRate(slide, 60);

            WorkspaceContentHost.Opacity = 1.0;
            WorkspaceSlideTransform.Y = 0;
            WorkspaceContentHost.BeginAnimation(OpacityProperty, fade);
            WorkspaceSlideTransform.BeginAnimation(System.Windows.Media.TranslateTransform.YProperty, slide);
        }

        /// <summary>
        /// Smoothly animates the navigation rail between expanded (236px) and collapsed (64px) widths.
        /// </summary>
        private void AnimateSidebarWidth(bool collapsed)
        {
            double targetWidth = collapsed ? 64 : 236;
            if (_themeService?.ReducedMotion == true)
            {
                SidebarRail.BeginAnimation(WidthProperty, null);
                SidebarRail.Width = targetWidth;
                return;
            }

            double currentWidth = SidebarRail.ActualWidth > 0 ? SidebarRail.ActualWidth : (collapsed ? 236 : 64);
            var anim = new DoubleAnimation(currentWidth, targetWidth, TimeSpan.FromMilliseconds(160))
            {
                EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut }
            };
            Timeline.SetDesiredFrameRate(anim, 60);
            SidebarRail.BeginAnimation(WidthProperty, anim);
        }

        /// <summary>
        /// Hooks the Win32 WndProc, applies native Windows 11 backdrop styling, and centers the window within the monitor work area.
        /// </summary>
        protected override void OnSourceInitialized(EventArgs e)
        {
            base.OnSourceInitialized(e);
            _hwndSource = PresentationSource.FromVisual(this) as HwndSource;
            _hwndSource?.AddHook(WndProc);
            SyncNativeWindowFrame();

            try
            {
                var workArea = SystemParameters.WorkArea;
                MaxWidth = workArea.Width;
                MaxHeight = workArea.Height;
                if (Width > workArea.Width) Width = Math.Max(MinWidth, workArea.Width * 0.94);
                if (Height > workArea.Height) Height = Math.Max(MinHeight, workArea.Height * 0.92);
                Left = workArea.Left + (workArea.Width - Width) / 2;
                Top = workArea.Top + (workArea.Height - Height) / 2;
            }
            catch { }
        }

        /// <summary>
        /// Intercepts <c>WM_NCHITTEST</c> so hovering the custom maximize button triggers Windows 11 Snap Layouts.
        /// </summary>
        private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
        {
            if (msg == WM_NCHITTEST)
            {
                int x = (short)(lParam.ToInt32() & 0xFFFF);
                int y = (short)((lParam.ToInt32() >> 16) & 0xFFFF);
                var screenPoint = new Point(x, y);

                if (IsPointInsideElement(screenPoint, TitlebarMaximizeButton))
                {
                    handled = true;
                    return new IntPtr(HTMAXBUTTON);
                }
            }
            return IntPtr.Zero;
        }

        /// <summary>
        /// Maps a physical screen coordinate against a WPF element's DPI-scaled bounds.
        /// </summary>
        private bool IsPointInsideElement(Point screenPoint, FrameworkElement? element)
        {
            if (element == null || !element.IsVisible) return false;
            try
            {
                var pos = element.PointToScreen(new Point(0, 0));
                var source = PresentationSource.FromVisual(this);
                double dpiScale = source?.CompositionTarget?.TransformToDevice.M11 ?? 1.0;
                var rect = new Rect(pos.X, pos.Y, element.ActualWidth * dpiScale, element.ActualHeight * dpiScale);
                return rect.Contains(screenPoint);
            }
            catch
            {
                return false;
            }
        }

        private void Window_SizeChanged(object sender, SizeChangedEventArgs e)
        {
            // Responsive auto-collapse on narrow windows (< 1040px) while keeping user control on wider screens
            if (e.NewSize.Width < 1040 && DataContext is ViewModels.MainWindowViewModel vm && vm.IsContextPanelOpen)
            {
                vm.IsContextPanelOpen = false;
            }
        }

        /// <summary>
        /// Minimizes the main window and opens the floating <see cref="MiniCompanionWindow"/> in the bottom-right corner.
        /// </summary>
        public void ShowMiniCompanion()
        {
            _isTaskbarMinimized = false;
            _miniWindow ??= App.Services.GetRequiredService<MiniCompanionWindow>();

            var workArea = SystemParameters.WorkArea;
            double targetHeight = _miniWindow.ActualHeight > 60 ? _miniWindow.ActualHeight : 280;
            _miniWindow.Left = workArea.Right - _miniWindow.Width - 24;
            _miniWindow.Top = Math.Max(workArea.Top + 16, workArea.Bottom - targetHeight - 24);

            if (WindowState != WindowState.Minimized)
            {
                WindowState = WindowState.Minimized;
            }

            _miniWindow.SyncGlassTheme();
            _miniWindow.Show();
            _miniWindow.Activate();
        }

        /// <summary>
        /// Hides the floating mini companion window if it is currently visible.
        /// </summary>
        public void HideMiniCompanion()
        {
            if (_miniWindow != null && _miniWindow.IsVisible)
            {
                _miniWindow.Hide();
            }
        }

        /// <summary>
        /// Minimizes directly to the Windows taskbar without spawning the floating mini companion.
        /// </summary>
        public void MinimizeToTaskbar()
        {
            _isTaskbarMinimized = true;
            HideMiniCompanion();
            WindowState = WindowState.Minimized;
        }

        /// <summary>
        /// Connects tray menu actions (Restore and Exit) to the main window on the UI dispatcher thread.
        /// </summary>
        public void AttachTrayService(TrayService tray)
        {
            _trayService = tray;
            tray.ShowMainWindowRequested += () => Dispatcher.Invoke(RestoreFromMini);
            tray.ExitCompletelyRequested += () => Dispatcher.Invoke(Close);
        }

        /// <summary>
        /// Dismisses the mini companion and brings the main window back to normal state and focus.
        /// </summary>
        public void RestoreFromMini()
        {
            _isTaskbarMinimized = false;
            HideMiniCompanion();
            if (WindowState == WindowState.Minimized)
            {
                WindowState = WindowState.Normal;
            }
            Show();
            Activate();
            _ = App.Services?.GetService<IIpcClient>()?.SetRuntimePostureAsync("desktop_ui_active");
        }

        /// <summary>
        /// Routes standard minimize events to the mini companion unless an explicit taskbar minimize was requested.
        /// </summary>
        protected override void OnStateChanged(EventArgs e)
        {
            base.OnStateChanged(e);
            if (WindowState == WindowState.Minimized)
            {
                if (!_isTaskbarMinimized)
                {
                    ShowMiniCompanion();
                }
            }
            else if (WindowState == WindowState.Normal || WindowState == WindowState.Maximized)
            {
                _isTaskbarMinimized = false;
                HideMiniCompanion();
            }
        }

        private void CompanionButton_Click(object sender, RoutedEventArgs e) => ShowMiniCompanion();

        private void Header_MouseLeftButtonDown(object sender, MouseButtonEventArgs e)
        {
            if (e.ButtonState == MouseButtonState.Pressed)
            {
                if (e.ClickCount == 2)
                {
                    WindowState = WindowState == WindowState.Maximized ? WindowState.Normal : WindowState.Maximized;
                }
                else
                {
                    DragMove();
                }
            }
        }

        private void MinimizeButton_Click(object sender, RoutedEventArgs e) => MinimizeToTaskbar();

        private void MaximizeButton_Click(object sender, RoutedEventArgs e) =>
            WindowState = WindowState == WindowState.Maximized ? WindowState.Normal : WindowState.Maximized;

        private void CloseButton_Click(object sender, RoutedEventArgs e) => Close();

        private bool _isAlwaysOnTop = false;

        private void PinButton_Click(object sender, RoutedEventArgs e)
        {
            _isAlwaysOnTop = !_isAlwaysOnTop;
            Topmost = _isAlwaysOnTop;
            if (sender is FrameworkElement fe)
            {
                fe.ToolTip = _isAlwaysOnTop ? "Always on Top: ON" : "Always on Top: OFF";
            }
        }

        /// <summary>
        /// Handles global shell shortcuts (Ctrl+1..0 page switching, Ctrl+K palette, Ctrl+B sidebar, Ctrl+J panel, F5 reconnect, Esc overlays).
        /// </summary>
        private void Window_PreviewKeyDown(object sender, KeyEventArgs e)
        {
            if (DataContext is not ViewModels.MainWindowViewModel vm) return;

            bool ctrl = (Keyboard.Modifiers & ModifierKeys.Control) == ModifierKeys.Control;
            if (ctrl)
            {
                switch (e.Key)
                {
                    case Key.M: ShowMiniCompanion(); e.Handled = true; return;
                    case Key.N: vm.StartNewConversation(); e.Handled = true; return;
                    case Key.K: vm.ToggleCommandPalette(); e.Handled = true; return;
                    case Key.B: vm.ToggleSidebar(); e.Handled = true; return;
                    case Key.J: vm.ToggleContextPanel(); e.Handled = true; return;
                    case Key.D1: vm.Navigate(NavigationPage.Home); e.Handled = true; return;
                    case Key.D2: vm.Navigate(NavigationPage.Chat); e.Handled = true; return;
                    case Key.D3: vm.Navigate(NavigationPage.Voice); e.Handled = true; return;
                    case Key.D4: vm.Navigate(NavigationPage.Memory); e.Handled = true; return;
                    case Key.D5: vm.Navigate(NavigationPage.Workflows); e.Handled = true; return;
                    case Key.D6: vm.Navigate(NavigationPage.ComputerUse); e.Handled = true; return;
                    case Key.D7: vm.Navigate(NavigationPage.BrowserSessions); e.Handled = true; return;
                    case Key.D8: vm.Navigate(NavigationPage.Automation); e.Handled = true; return;
                    case Key.D9: vm.Navigate(NavigationPage.Vision); e.Handled = true; return;
                    case Key.D0: vm.Navigate(NavigationPage.Security); e.Handled = true; return;
                    case Key.OemComma: vm.Navigate(NavigationPage.Settings); e.Handled = true; return;
                }
            }
            else if (e.Key == Key.F5)
            {
                vm.ReconnectBackendCommand.Execute(null);
                e.Handled = true;
            }
            else if (e.Key == Key.Escape)
            {
                if (vm.Confirmation is { IsOpen: true })
                {
                    vm.Confirmation.Cancel();
                    e.Handled = true;
                }
                else if (vm.IsCommandPaletteOpen)
                {
                    vm.CloseCommandPalette();
                    e.Handled = true;
                }
                else if (vm.IsNotificationDrawerOpen)
                {
                    vm.ToggleNotificationDrawer();
                    e.Handled = true;
                }
                else if (vm.IsHelpAboutOpen)
                {
                    vm.IsHelpAboutOpen = false;
                    e.Handled = true;
                }
                else if (vm.IsPrivacyPopupOpen)
                {
                    vm.TogglePrivacyPopup();
                    e.Handled = true;
                }
            }
        }
    }
}
