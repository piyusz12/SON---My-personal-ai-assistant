// SON.Desktop/Services/StartupManager.cs — Explicit Per-User Opt-In Windows Login Startup (No Admin Rights)
//
// Architectural role in SON.Desktop:
//   - Manages optional launch-at-login via the per-user HKCU Run registry key with `--tray` so background
//     routines can resume at sign-in without requiring elevation or installing a Windows Service.
using System;
using System.Diagnostics;
using Microsoft.Win32;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Reads and updates the per-user Windows login startup registry entry for SON Desktop.
    /// </summary>
    public static class StartupManager
    {
        private const string RunKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
        private const string AppEntryName = "SON_Desktop";

        public static string DisclosureText =>
            "Optional per-user startup adds an entry to HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run (no admin privileges, no hidden Windows service). You can turn it off anytime.";

        /// <summary>Checks whether the current user has SON Desktop registered in HKCU Run.</summary>
        public static bool IsStartAtLoginEnabled()
        {
            if (!OperatingSystem.IsWindows()) return false;
            try
            {
                using var key = Registry.CurrentUser.OpenSubKey(RunKeyPath, writable: false);
                var val = key?.GetValue(AppEntryName) as string;
                return !string.IsNullOrWhiteSpace(val);
            }
            catch
            {
                return false;
            }
        }

        /// <summary>Adds or removes the per-user HKCU Run entry (launching with <c>--tray</c> when enabled).</summary>
        public static (bool Success, string Message) SetStartAtLogin(bool enabled)
        {
            if (!OperatingSystem.IsWindows())
            {
                return (false, "Windows login startup is supported only on Windows.");
            }
            try
            {
                using var key = Registry.CurrentUser.OpenSubKey(RunKeyPath, writable: true)
                    ?? Registry.CurrentUser.CreateSubKey(RunKeyPath, writable: true);
                if (key == null)
                {
                    return (false, "Unable to open HKCU Run registry key.");
                }

                if (enabled)
                {
                    string? exe = Environment.ProcessPath ?? Process.GetCurrentProcess().MainModule?.FileName;
                    if (string.IsNullOrWhiteSpace(exe))
                    {
                        return (false, "Cannot determine current SON.Desktop executable path.");
                    }
                    key.SetValue(AppEntryName, $"\"{exe}\" --tray");
                    return (true, "Enabled per-user startup at Windows login (HKCU Run).");
                }
                else
                {
                    if (key.GetValue(AppEntryName) != null)
                    {
                        key.DeleteValue(AppEntryName, throwOnMissingValue: false);
                    }
                    return (true, "Disabled per-user Windows login startup cleanly.");
                }
            }
            catch (Exception ex)
            {
                return (false, $"Startup configuration error: {ex.Message}");
            }
        }
    }
}
