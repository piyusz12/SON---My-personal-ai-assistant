// SON.Desktop/Services/SonPaths.cs — Centralized User Data & Runtime Directory Layout
//
// Architectural role in SON.Desktop:
//   - Separates read-only application binaries from writable LocalAppData runtime directories (`%LOCALAPPDATA%\SON`
//     or `SON_ROOT_DIR` override) for config, SQLite/vector memory, skills, logs, screenshots, and IPC tokens.
//   - Provides best-effort one-time migration (`SeedLegacyUserDataIfNeeded`) from repo-local data folders.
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
        public static string ConfigDirectory => Ensure("config");
        public static string MemoryDirectory => Ensure("memory");
        public static string SkillsDirectory => Ensure("skills");
        public static string LogsDirectory => Ensure("logs");
        public static string ScreenshotsDirectory => Ensure(Path.Combine("data", "screenshots"));
        public static string IpcTokenFilePath => Path.Combine(ConfigDirectory, ".ipc_session_token");
        public static string PathInData(string relativePath) => Path.Combine(DataRoot, relativePath);

        /// <summary>Ensures all standard SON LocalAppData subdirectories exist on disk.</summary>
        public static void EnsureLayout()
        {
            foreach (var directory in new[] { DataRoot, DataDirectory, ConfigDirectory, MemoryDirectory, SkillsDirectory, LogsDirectory, ScreenshotsDirectory }) { }
        }

        /// <summary>
        /// Safely seeds legacy user databases, config files, and skills from a nearby repository root
        /// into the runtime LocalAppData layout when destination files are missing.
        /// Skipped when <c>SON_ROOT_DIR</c> is explicitly set (isolated test/profile roots) unless <c>SON_SEED_LEGACY=1</c>.
        /// </summary>
        public static void SeedLegacyUserDataIfNeeded()
        {
            try
            {
                EnsureLayout();
                if (!string.IsNullOrWhiteSpace(Environment.GetEnvironmentVariable("SON_ROOT_DIR")) &&
                    !string.Equals(Environment.GetEnvironmentVariable("SON_SEED_LEGACY"), "1", StringComparison.Ordinal))
                {
                    return;
                }
                string? legacyRoot = FindLegacyRepoRoot();
                if (string.IsNullOrEmpty(legacyRoot) ||
                    string.Equals(Path.GetFullPath(legacyRoot), Path.GetFullPath(DataRoot), StringComparison.OrdinalIgnoreCase))
                {
                    return;
                }

                // 1. Seed config JSON files if missing
                foreach (string name in new[] { "contacts.json", "routines.json", "mcp_servers.json" })
                {
                    CopyIfMissing(Path.Combine(legacyRoot, "config", name), Path.Combine(ConfigDirectory, name));
                }

                // 2. Seed automations.json if missing
                CopyIfMissing(Path.Combine(legacyRoot, "data", "automations.json"), Path.Combine(DataDirectory, "automations.json"));

                // 3. Seed legacy Chroma vector database if missing
                CopyIfMissing(Path.Combine(legacyRoot, "memory", "chroma.sqlite3"), Path.Combine(MemoryDirectory, "chroma.sqlite3"));

                // 4. Seed structured & vector SQLite databases if destination doesn't exist yet
                CopyIfMissing(Path.Combine(legacyRoot, "memory", "son_structured.db"), Path.Combine(MemoryDirectory, "son_structured.db"));
                CopyIfMissing(Path.Combine(legacyRoot, "memory", "son_vectors.db"), Path.Combine(MemoryDirectory, "son_vectors.db"));

                // 5. Seed skill manifests recursively if missing
                string legacySkills = Path.Combine(legacyRoot, "skills");
                if (Directory.Exists(legacySkills))
                {
                    CopyDirectoryFilesIfMissing(legacySkills, SkillsDirectory);
                }
            }
            catch
            {
                // Best-effort migration should never abort startup
            }
        }

        private static string? FindLegacyRepoRoot()
        {
            string? dir = AppContext.BaseDirectory;
            for (int i = 0; i < 6 && !string.IsNullOrEmpty(dir); i++)
            {
                if (File.Exists(Path.Combine(dir, "memory", "son_structured.db")) ||
                    File.Exists(Path.Combine(dir, "config", "routines.json")))
                {
                    return dir;
                }
                dir = Directory.GetParent(dir)?.FullName;
            }
            const string defaultRepo = @"C:\AI\SON";
            if (File.Exists(Path.Combine(defaultRepo, "memory", "son_structured.db")))
            {
                return defaultRepo;
            }
            return null;
        }

        private static void CopyIfMissing(string src, string dst)
        {
            if (File.Exists(src) && !File.Exists(dst))
            {
                Directory.CreateDirectory(Path.GetDirectoryName(dst)!);
                File.Copy(src, dst, overwrite: false);
            }
        }

        private static void CopyDirectoryFilesIfMissing(string srcDir, string dstDir)
        {
            Directory.CreateDirectory(dstDir);
            foreach (string file in Directory.GetFiles(srcDir))
            {
                string destFile = Path.Combine(dstDir, Path.GetFileName(file));
                if (!File.Exists(destFile))
                {
                    File.Copy(file, destFile, overwrite: false);
                }
            }
            foreach (string sub in Directory.GetDirectories(srcDir))
            {
                CopyDirectoryFilesIfMissing(sub, Path.Combine(dstDir, Path.GetFileName(sub)));
            }
        }

        private static string Ensure(string relativePath)
        {
            var path = Path.Combine(DataRoot, relativePath);
            Directory.CreateDirectory(path);
            return path;
        }
    }
}
