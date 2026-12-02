using System;
using System.IO;

namespace SON.Desktop.Services
{
    /// <summary>Separates immutable program files from mutable per-user SON data.</summary>
    public static class SonPaths
    {
        public static string InstallDirectory => AppContext.BaseDirectory.TrimEnd(Path.DirectorySeparatorChar);

        public static string DataRoot
        {
            get
            {
                var explicitRoot = Environment.GetEnvironmentVariable("SON_ROOT_DIR");
                if (!string.IsNullOrWhiteSpace(explicitRoot)) return Path.GetFullPath(explicitRoot);
                return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "SON");
            }
        }

        public static string DataDirectory => Ensure("data");
        public static string LogsDirectory => Ensure("logs");
        public static string ScreenshotsDirectory => Ensure(Path.Combine("data", "screenshots"));
        public static string PathInData(string relativePath) => Path.Combine(DataRoot, relativePath);

        public static void EnsureLayout()
        {
            foreach (var directory in new[] { DataRoot, DataDirectory, LogsDirectory, Ensure("memory"), ScreenshotsDirectory }) { }
        }

        private static string Ensure(string relativePath)
        {
            var path = Path.Combine(DataRoot, relativePath);
            Directory.CreateDirectory(path);
            return path;
        }
    }
}
