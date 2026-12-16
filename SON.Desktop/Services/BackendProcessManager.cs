// SON.Desktop/Services/BackendProcessManager.cs — Native Rust Backend Lifecycle Supervisor
//
// Architectural role in SON.Desktop:
//   - Ensures `son-backend.exe` is running and authenticated before ViewModels issue IPC calls.
//   - Serializes start/stop transitions with a SemaphoreSlim so concurrent callers do not spawn duplicate backends.
//   - Generates an ephemeral per-launch IPC auth token, passes it via environment + token file, and binds the child
//     process to a Windows Job Object (`ChildProcessTracker`) so no orphaned backend remains if the UI crashes.
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Supervises the native Rust backend executable lifecycle, authentication handshake,
    /// stdout/stderr streaming, and Windows Job Object process-tree cleanup.
    /// </summary>
    public class BackendProcessManager : IBackendProcessManager
    {
        private readonly IIpcClient _ipcClient;
        private Process? _backendProcess;
        private readonly SemaphoreSlim _lock = new(1, 1);
        private bool _disposed;
        private volatile bool _intentionalStop;

        public bool IsBackendRunning => (_backendProcess != null && !_backendProcess.HasExited) || _ipcClient.IsConnected;
        public bool WasSpawnedByUs => _backendProcess != null;
        public string? LastError { get; private set; }

        public event EventHandler<string>? OutputReceived;
        public event EventHandler<string>? ErrorReceived;
        public event EventHandler<int>? BackendExited;

        /// <summary>
        /// Initializes the supervisor with the shared <see cref="IIpcClient"/> used for pipe probing and handshake.
        /// </summary>
        public BackendProcessManager(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
        }

        /// <summary>
        /// Ensures an authenticated backend session is available: first probes an existing pipe, replaces stale
        /// unauthorized instances if needed, or launches <c>son-backend.exe</c> and polls with adaptive backoff.
        /// </summary>
        public async Task<bool> EnsureBackendRunningAsync(CancellationToken cancellationToken = default)
        {
            await _lock.WaitAsync(cancellationToken);
            try
            {
                SonPaths.SeedLegacyUserDataIfNeeded();

                // 1. Check if backend is already listening on the pipe and authenticate using the local session token
                bool connected = await _ipcClient.ConnectAsync(cancellationToken);
                if (connected)
                {
                    if (string.IsNullOrEmpty(_ipcClient.AuthToken) && File.Exists(SonPaths.IpcTokenFilePath))
                    {
                        try
                        {
                            _ipcClient.AuthToken = File.ReadAllText(SonPaths.IpcTokenFilePath).Trim();
                        }
                        catch { }
                    }

                    var hs = await _ipcClient.HandshakeAsync("usr_primary", cancellationToken);
                    if (hs != null && string.Equals(hs.Status, "AUTHENTICATED", StringComparison.Ordinal))
                    {
                        return true;
                    }

                    // Existing backend holds a stale/orphaned token; restart it cleanly so desktop isn't stuck unauthorized
                    await _ipcClient.DisconnectAsync();
                    try
                    {
                        foreach (var stale in Process.GetProcessesByName("son-backend"))
                        {
                            using (stale)
                            {
                                try { stale.Kill(entireProcessTree: true); stale.WaitForExit(1000); } catch { }
                            }
                        }
                    }
                    catch { }
                }

                // 2. If not connected, start the Native Rust backend process safely (No Shell Execution, No Python)
                string rustExe = FindRustBackendExecutable();
                // Program files are read-only after installation; all mutable state lives in LocalAppData.
                SonPaths.EnsureLayout();
                string projectRoot = SonPaths.DataRoot;
                string ephemeralIpcToken = Guid.NewGuid().ToString("N");
                _ipcClient.AuthToken = ephemeralIpcToken;
                try
                {
                    File.WriteAllText(SonPaths.IpcTokenFilePath, ephemeralIpcToken);
                }
                catch { }

                var startInfo = new ProcessStartInfo
                {
                    FileName = rustExe,
                    Arguments = $"--root-dir \"{projectRoot}\"",
                    WorkingDirectory = projectRoot,
                    UseShellExecute = false, // Critical security requirement: Never use shell execution
                    CreateNoWindow = true,
                    RedirectStandardOutput = true,
                    RedirectStandardError = true,
                };

                startInfo.EnvironmentVariables["SON_ROOT_DIR"] = projectRoot;
                startInfo.EnvironmentVariables["SON_IPC_TOKEN"] = ephemeralIpcToken;

                try { _backendProcess?.Dispose(); } catch { }
                _backendProcess = new Process { StartInfo = startInfo, EnableRaisingEvents = true };
                _intentionalStop = false;
                _backendProcess.OutputDataReceived += (s, e) =>
                {
                    if (e.Data != null) OutputReceived?.Invoke(this, e.Data);
                };
                _backendProcess.ErrorDataReceived += (s, e) =>
                {
                    if (e.Data != null)
                    {
                        LastError = e.Data;
                        ErrorReceived?.Invoke(this, e.Data);
                    }
                };
                _backendProcess.Exited += (s, e) =>
                {
                    if (_intentionalStop) return;
                    int exitCode = -1;
                    if (s is Process proc)
                    {
                        try { exitCode = proc.ExitCode; } catch { }
                    }
                    BackendExited?.Invoke(this, exitCode);
                };

                _backendProcess.Start();
                ChildProcessTracker.AddProcess(_backendProcess);
                _backendProcess.BeginOutputReadLine();
                _backendProcess.BeginErrorReadLine();

                // 3. Fast adaptive-backoff retry connecting to the pipe (up to ~8.5 seconds total)
                int[] retryDelaysMs = { 35, 50, 75, 100, 125, 150, 200, 250, 300, 350, 400, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500 };
                for (int attempt = 0; attempt < retryDelaysMs.Length; attempt++)
                {
                    cancellationToken.ThrowIfCancellationRequested();
                    if (_backendProcess.HasExited)
                    {
                        LastError = $"Backend process exited prematurely with code {_backendProcess.ExitCode}.";
                        return false;
                    }

                    await Task.Delay(retryDelaysMs[attempt], cancellationToken);
                    if (await _ipcClient.ConnectAsync(cancellationToken))
                    {
                        var hs = await _ipcClient.HandshakeAsync("usr_primary", cancellationToken);
                        if (hs != null && string.Equals(hs.Status, "AUTHENTICATED", StringComparison.Ordinal))
                        {
                            return true;
                        }
                        LastError = hs?.Error ?? "Backend handshake did not authenticate cleanly.";
                        await _ipcClient.DisconnectAsync();
                        return false;
                    }
                }

                LastError = "Timed out waiting for backend named pipe to become available.";
                return false;
            }
            catch (Exception ex)
            {
                LastError = ex.Message;
                return false;
            }
            finally
            {
                _lock.Release();
            }
        }

        /// <summary>
        /// Intentionally disconnects IPC and kills the spawned backend process tree.
        /// </summary>
        public async Task StopBackendAsync()
        {
            await _lock.WaitAsync().ConfigureAwait(false);
            try
            {
                _intentionalStop = true;
                await _ipcClient.DisconnectAsync().ConfigureAwait(false);

                if (_backendProcess != null && !_backendProcess.HasExited)
                {
                    try
                    {
                        _backendProcess.Kill(entireProcessTree: true);
                        await _backendProcess.WaitForExitAsync().ConfigureAwait(false);
                    }
                    catch (Exception)
                    {
                        // Ignore process cleanup errors on shutdown
                    }
                    finally
                    {
                        _backendProcess.Dispose();
                        _backendProcess = null;
                    }
                }
                try
                {
                    if (File.Exists(SonPaths.IpcTokenFilePath))
                    {
                        File.Delete(SonPaths.IpcTokenFilePath);
                    }
                }
                catch { }
            }
            finally
            {
                _lock.Release();
            }
        }

        /// <summary>
        /// Resolves <c>son-backend.exe</c> from the deployed app directory or local Cargo release/debug targets.
        /// </summary>
        private static string FindRustBackendExecutable()
        {
            string[] candidates = new[]
            {
                Path.Combine(AppContext.BaseDirectory, "son-backend.exe"),
                @"C:\AI\SON\target\release\son-backend.exe",
                @"C:\AI\SON\target\debug\son-backend.exe",
            };

            foreach (var candidate in candidates)
            {
                if (File.Exists(candidate))
                {
                    return candidate;
                }
            }

            throw new FileNotFoundException(
                "Native Rust backend binary (son-backend.exe) was not found in the SON installation.",
                Path.Combine(AppContext.BaseDirectory, "son-backend.exe"));
        }

        /// <summary>
        /// Synchronously stops the managed backend and releases synchronization primitives on app exit.
        /// </summary>
        public void Dispose()
        {
            if (_disposed) return;
            _disposed = true;
            try
            {
                if (!Task.Run(StopBackendAsync).Wait(1500))
                {
                    try { _backendProcess?.Kill(entireProcessTree: true); } catch { }
                }
            }
            catch
            {
                try { _backendProcess?.Kill(entireProcessTree: true); } catch { }
            }
            _lock.Dispose();
        }
    }

    /// <summary>
    /// Windows Job Object wrapper configured with <c>JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE</c>
    /// so child backend processes terminate automatically if the WPF process exits abnormally.
    /// </summary>
    internal static class ChildProcessTracker
    {
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr CreateJobObject(IntPtr lpJobAttributes, string? lpName);

        [DllImport("kernel32.dll")]
        private static extern bool SetInformationJobObject(IntPtr hJob, JobObjectInfoType infoType, IntPtr lpJobObjectInfo, uint cbJobObjectInfoLength);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool AssignProcessToJobObject(IntPtr hJob, IntPtr hProcess);

        private static readonly IntPtr s_jobHandle;

        static ChildProcessTracker()
        {
            if (OperatingSystem.IsWindows())
            {
                s_jobHandle = CreateJobObject(IntPtr.Zero, null);
                var info = new JOBOBJECT_BASIC_LIMIT_INFORMATION
                {
                    LimitFlags = 0x2000 // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                };
                var extendedInfo = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION
                {
                    BasicLimitInformation = info
                };

                int length = Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION));
                IntPtr extendedInfoPtr = Marshal.AllocHGlobal(length);
                try
                {
                    Marshal.StructureToPtr(extendedInfo, extendedInfoPtr, false);
                    SetInformationJobObject(s_jobHandle, JobObjectInfoType.ExtendedLimitInformation, extendedInfoPtr, (uint)length);
                }
                finally
                {
                    Marshal.FreeHGlobal(extendedInfoPtr);
                }
            }
        }

        public static void AddProcess(Process process)
        {
            if (OperatingSystem.IsWindows() && s_jobHandle != IntPtr.Zero)
            {
                try
                {
                    AssignProcessToJobObject(s_jobHandle, process.Handle);
                }
                catch { }
            }
        }

        private enum JobObjectInfoType
        {
            ExtendedLimitInformation = 9
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct JOBOBJECT_BASIC_LIMIT_INFORMATION
        {
            public long PerProcessUserTimeLimit;
            public long PerJobUserTimeLimit;
            public uint LimitFlags;
            public UIntPtr MinimumWorkingSetSize;
            public UIntPtr MaximumWorkingSetSize;
            public uint ActiveProcessLimit;
            public UIntPtr Affinity;
            public uint PriorityClass;
            public uint SchedulingClass;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct IO_COUNTERS
        {
            public ulong ReadOperationCount;
            public ulong WriteOperationCount;
            public ulong OtherOperationCount;
            public ulong ReadTransferCount;
            public ulong WriteTransferCount;
            public ulong OtherTransferCount;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION
        {
            public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
            public IO_COUNTERS IoInfo;
            public UIntPtr ProcessMemoryLimit;
            public UIntPtr JobMemoryLimit;
            public UIntPtr PeakProcessMemoryLimit;
            public UIntPtr PeakJobMemoryLimit;
        }
    }
}

