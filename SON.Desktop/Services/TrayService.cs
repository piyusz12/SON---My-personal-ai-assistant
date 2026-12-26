// SON.Desktop/Services/TrayService.cs — System Tray Host & User Lifecycle Controls
//
// Architectural role in SON.Desktop:
//   - Hosts the Windows Forms NotifyIcon tray icon and context menu so MainWindow can hide to the tray
//     while scheduled automation routines continue running in the background.
//   - Emits lifecycle events wired in App.xaml.cs (global pause/resume/stop IPC) and MainWindow.xaml.cs (restore/exit).
using System;
using System.Drawing;
using System.Windows;
using Forms = System.Windows.Forms;

namespace SON.Desktop.Services
{
    /// <summary>
    /// System tray icon host providing quick automation controls, balloon notifications, and explicit app exit.
    /// </summary>
    public sealed class TrayService : IDisposable
    {
        private Forms.NotifyIcon? _notifyIcon;
        private bool _disposed;

        public bool ContinueRunningInTray { get; set; } = true;
        public bool IsExitRequested { get; private set; }

        public event Action? ShowMainWindowRequested;
        public event Action? PauseAllRequested;
        public event Action? ResumeAllRequested;
        public event Action? StopActiveRunsRequested;
        public event Action? ExitCompletelyRequested;

        /// <summary>Creates the Windows tray icon and context menu, degrading silently in headless sessions.</summary>
        public void InitializeTray()
        {
            if (!OperatingSystem.IsWindows() || _notifyIcon != null) return;
            try
            {
                Icon? icon = null;
                try
                {
                    var uri = new Uri("pack://application:,,,/Resources/son_icon.ico", UriKind.Absolute);
                    var streamInfo = Application.GetResourceStream(uri);
                    if (streamInfo != null)
                    {
                        icon = new Icon(streamInfo.Stream);
                    }
                }
                catch { }

                var menu = new Forms.ContextMenuStrip();
                menu.Items.Add("Open SON — Sentient Operating Nexus", null, (_, _) => ShowMainWindowRequested?.Invoke());
                menu.Items.Add(new Forms.ToolStripSeparator());
                menu.Items.Add("Pause All Automation", null, (_, _) => PauseAllRequested?.Invoke());
                menu.Items.Add("Resume Automation", null, (_, _) => ResumeAllRequested?.Invoke());
                menu.Items.Add("Stop Active Runs Safely", null, (_, _) => StopActiveRunsRequested?.Invoke());
                menu.Items.Add(new Forms.ToolStripSeparator());
                menu.Items.Add("Exit SON Completely", null, (_, _) => RequestCompleteExit());

                _notifyIcon = new Forms.NotifyIcon
                {
                    Icon = icon ?? SystemIcons.Application,
                    Text = "SON — Sentient Operating Nexus",
                    ContextMenuStrip = menu,
                    Visible = true
                };
                _notifyIcon.DoubleClick += (_, _) => ShowMainWindowRequested?.Invoke();
            }
            catch
            {
                // Gracefully degrade on headless/CI sessions without an interactive tray shell.
            }
        }

        /// <summary>Marks an intentional user exit so <see cref="Views.MainWindow"/> closes instead of hiding to tray.</summary>
        public void RequestCompleteExit()
        {
            IsExitRequested = true;
            ExitCompletelyRequested?.Invoke();
        }

        /// <summary>Displays a Windows tray balloon notification if the tray icon is initialized.</summary>
        public void ShowNotification(string title, string body, bool isErrorOrWarning = false)
        {
            if (_notifyIcon == null) return;
            try
            {
                var tipIcon = isErrorOrWarning ? Forms.ToolTipIcon.Warning : Forms.ToolTipIcon.Info;
                _notifyIcon.ShowBalloonTip(4000, title, body, tipIcon);
            }
            catch { }
        }

        public void Dispose()
        {
            if (_disposed) return;
            _disposed = true;
            if (_notifyIcon != null)
            {
                _notifyIcon.Visible = false;
                _notifyIcon.Dispose();
                _notifyIcon = null;
            }
        }
    }
}
