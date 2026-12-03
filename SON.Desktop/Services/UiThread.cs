// SON.Desktop/Services/UiThread.cs — Safe UI Dispatcher Marshal Helper for Both Runtime & Headless Tests
using System;
using System.Windows;

namespace SON.Desktop.Services
{
    public static class UiThread
    {
        public static void Run(Action action)
        {
            var disp = Application.Current?.Dispatcher;
            if (disp == null ||
                disp.CheckAccess() ||
                disp.HasShutdownStarted ||
                disp.HasShutdownFinished ||
                !disp.Thread.IsAlive)
            {
                action();
            }
            else
            {
                disp.Invoke(action);
            }
        }
    }
}
