// SON.Desktop/Views/MiniCompanionWindow.xaml.cs
//
// Architectural role in SON.Desktop:
//   - Transparent Apple Liquid Glass floating companion window shown when MainWindow minimizes into companion mode.
//   - Enables hardware-accelerated Windows 11 Acrylic blur-behind (`WindowBackdropHelper.ApplyLiquidGlassBackdrop`)
//     with live Dark/Light theme syncing, entrance spring animation, compact pill toggle, and 120fps drag support.
using System;
using System.Windows;
using System.Windows.Input;
using System.Windows.Media.Animation;
using SON.Desktop.Services;
using SON.Desktop.ViewModels;

namespace SON.Desktop.Views
{
    /// <summary>
    /// Transparent Apple Liquid Glass floating companion window providing quick prompt submission,
    /// compact Dynamic-Island pill mode, and voice/vision actions while the main window is minimized.
    /// </summary>
    public partial class MiniCompanionWindow : Window
    {
        private readonly MiniCompanionViewModel _viewModel;
        private IThemeService? _themeService;
        private bool _themeHooked;

        /// <summary>
        /// Binds <see cref="MiniCompanionViewModel"/> and subscribes to window restore/minimize and theme updates.
        /// </summary>
        public MiniCompanionWindow(MiniCompanionViewModel viewModel, IThemeService? themeService = null)
        {
            InitializeComponent();
            _viewModel = viewModel;
            _themeService = themeService;
            DataContext = _viewModel;

            _viewModel.RequestRestoreMainWindow += RestoreFullApp;
            _viewModel.RequestMinimizeToTaskbar += MinimizeToTaskbar;
            _viewModel.RequestCloseMini += RestoreFullApp;

            Loaded += (_, _) =>
            {
                AttachThemeObserver();
                SyncGlassTheme();
                PlayEntranceAnimation();
            };

            IsVisibleChanged += (_, e) =>
            {
                if (e.NewValue is true && IsLoaded)
                {
                    SyncGlassTheme();
                    PlayEntranceAnimation();
                }
            };

            Closed += (_, _) =>
            {
                if (_themeService != null)
                {
                    _themeService.PreferencesChanged -= ThemeService_PreferencesChanged;
                }
            };
        }

        protected override void OnSourceInitialized(EventArgs e)
        {
            base.OnSourceInitialized(e);
            AttachThemeObserver();
            SyncGlassTheme();
        }

        private void AttachThemeObserver()
        {
            if (_themeService == null)
            {
                try { _themeService = App.Services?.GetService(typeof(IThemeService)) as IThemeService; } catch { }
            }
            if (_themeService != null && !_themeHooked)
            {
                _themeService.PreferencesChanged += ThemeService_PreferencesChanged;
                _themeHooked = true;
            }
        }

        private void ThemeService_PreferencesChanged(object? sender, EventArgs e) =>
            Dispatcher.BeginInvoke(SyncGlassTheme);

        /// <summary>
        /// Applies theme-matched Windows 11 Acrylic liquid glass backdrop and specular border tint.
        /// </summary>
        public void SyncGlassTheme()
        {
            bool isDark = _themeService?.CurrentTheme == null ||
                          !_themeService.CurrentTheme.Contains("Light", StringComparison.OrdinalIgnoreCase);
            WindowBackdropHelper.ApplyLiquidGlassBackdrop(this, isDark);
        }

        private void PlayEntranceAnimation()
        {
            if (_themeService?.ReducedMotion == true)
            {
                GlassShellRoot.BeginAnimation(OpacityProperty, null);
                MiniSlideTransform.BeginAnimation(System.Windows.Media.TranslateTransform.YProperty, null);
                GlassShellRoot.Opacity = 1.0;
                MiniSlideTransform.Y = 0;
                return;
            }

            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            var fade = new DoubleAnimation(0.0, 1.0, TimeSpan.FromMilliseconds(180))
            {
                EasingFunction = ease,
                FillBehavior = FillBehavior.Stop
            };
            var slide = new DoubleAnimation(10.0, 0.0, TimeSpan.FromMilliseconds(200))
            {
                EasingFunction = ease,
                FillBehavior = FillBehavior.Stop
            };
            Timeline.SetDesiredFrameRate(fade, 60);
            Timeline.SetDesiredFrameRate(slide, 60);

            GlassShellRoot.Opacity = 1.0;
            MiniSlideTransform.Y = 0;
            GlassShellRoot.BeginAnimation(OpacityProperty, fade);
            MiniSlideTransform.BeginAnimation(System.Windows.Media.TranslateTransform.YProperty, slide);
        }

        /// <summary>
        /// Hides the mini overlay and restores the full <see cref="MainWindow"/>.
        /// </summary>
        private void RestoreFullApp()
        {
            Hide();
            if (Application.Current?.MainWindow is MainWindow main)
            {
                main.RestoreFromMini();
            }
        }

        /// <summary>
        /// Hides the mini overlay and minimizes <see cref="MainWindow"/> to the Windows taskbar.
        /// </summary>
        private void MinimizeToTaskbar()
        {
            Hide();
            if (Application.Current?.MainWindow is MainWindow main)
            {
                main.MinimizeToTaskbar();
            }
        }

        /// <summary>
        /// Supports dragging the transparent glass window or double-clicking to expand back to the main shell.
        /// </summary>
        private void Window_MouseLeftButtonDown(object sender, MouseButtonEventArgs e)
        {
            if (e.ButtonState == MouseButtonState.Pressed)
            {
                if (e.ClickCount == 2)
                {
                    RestoreFullApp();
                }
                else
                {
                    try { DragMove(); } catch { }
                }
            }
        }

        /// <summary>
        /// Submits the prompt on Enter while allowing Shift+Enter to insert newlines.
        /// </summary>
        private void MiniInputBox_PreviewKeyDown(object sender, KeyEventArgs e)
        {
            if (e.Key == Key.Enter && !Keyboard.Modifiers.HasFlag(ModifierKeys.Shift))
            {
                e.Handled = true;
                if (_viewModel.SubmitPromptCommand.CanExecute(null))
                {
                    _viewModel.SubmitPromptCommand.Execute(null);
                }
            }
        }
    }
}
