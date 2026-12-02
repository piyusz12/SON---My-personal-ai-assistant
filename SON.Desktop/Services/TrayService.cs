// SON.Desktop/Services/TrayService.cs — System Tray Host & User Lifecycle Controls
using System;
using System.Drawing;
using System.Windows;
using Forms = System.Windows.Forms;

namespace SON.Desktop.Services
{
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
                menu.Items.Add("Open SON Desktop", null, (_, _) => ShowMainWindowRequested?.Invoke());
                menu.Items.Add(new Forms.ToolStripSeparator());
                menu.Items.Add("Pause All Automation", null, (_, _) => PauseAllRequested?.Invoke());
                menu.Items.Add("Resume Automation", null, (_, _) => ResumeAllRequested?.Invoke());
                menu.Items.Add("Stop Active Runs Safely", null, (_, _) => StopActiveRunsRequested?.Invoke());
                menu.Items.Add(new Forms.ToolStripSeparator());
                menu.Items.Add("Exit SON Completely", null, (_, _) => RequestCompleteExit());

                _notifyIcon = new Forms.NotifyIcon
                {
                    Icon = icon ?? SystemIcons.Application,
                    Text = "SON V4.2 — Background Agent",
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

        public void RequestCompleteExit()
        {
            IsExitRequested = true;
            ExitCompletelyRequested?.Invoke();
        }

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
