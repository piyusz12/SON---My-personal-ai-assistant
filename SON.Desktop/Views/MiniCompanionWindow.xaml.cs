// SON.Desktop/Views/MiniCompanionWindow.xaml.cs
//
// Architectural role in SON.Desktop:
//   - Compact always-available floating companion window shown when MainWindow is minimized into companion mode.
//   - Binds to MiniCompanionViewModel and translates window-level events (restore, drag-move, double-click, Enter submit).
using System.Windows;
using System.Windows.Input;
using SON.Desktop.ViewModels;

namespace SON.Desktop.Views
{
    /// <summary>
    /// Floating compact overlay window providing quick prompt submission and voice/status visibility
    /// while the main SON window is minimized.
    /// </summary>
    public partial class MiniCompanionWindow : Window
    {
        private readonly MiniCompanionViewModel _viewModel;

        /// <summary>
        /// Binds <see cref="MiniCompanionViewModel"/> and subscribes to window restore/minimize requests.
        /// </summary>
        public MiniCompanionWindow(MiniCompanionViewModel viewModel)
        {
            InitializeComponent();
            _viewModel = viewModel;
            DataContext = _viewModel;

            _viewModel.RequestRestoreMainWindow += RestoreFullApp;
            _viewModel.RequestMinimizeToTaskbar += MinimizeToTaskbar;
            _viewModel.RequestCloseMini += RestoreFullApp;
        }

        /// <summary>
        /// Hides the mini overlay and restores the full <see cref="MainWindow"/>.
        /// </summary>
        private void RestoreFullApp()
        {
            Hide();
            if (Application.Current.MainWindow is MainWindow main)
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
            if (Application.Current.MainWindow is MainWindow main)
            {
                main.MinimizeToTaskbar();
            }
        }

        /// <summary>
        /// Supports dragging the frameless companion window or double-clicking to expand back to the main shell.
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
                    DragMove();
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
