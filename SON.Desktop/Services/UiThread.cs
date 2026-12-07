// SON.Desktop/Services/UiThread.cs — Safe UI Dispatcher Marshal Helper for Both Runtime & Headless Tests
//
// Architectural role in SON.Desktop:
//   - Provides a lightweight UI-thread marshaling helper used by services and ViewModels before mutating
//     ObservableCollections or bound properties from background async/timer continuations.
//   - Executes inline when already on the Dispatcher thread or when running in headless/unit-test environments.
using System;
using System.Windows;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Helper for safely marshaling UI state updates onto the WPF Dispatcher thread.
    /// </summary>
    public static class UiThread
    {
        /// <summary>
        /// Executes <paramref name="action"/> immediately if on the UI thread (or without an active Dispatcher),
        /// otherwise marshals it synchronously via <c>Dispatcher.Invoke</c>.
        /// </summary>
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
