// SON.Desktop/Services/IBackendProcessManager.cs — Native Backend Lifecycle Interface
//
// Architectural role in SON.Desktop:
//   - Abstracts starting, authenticating, monitoring, and cleanly stopping the local `son-backend.exe` process.
//   - Consumed by MainWindowViewModel at startup/reconnect and by App.OnExit during shutdown.
using System;
using System.Threading;
using System.Threading.Tasks;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Contract for supervising the local SON backend process and streaming its diagnostic output.
    /// </summary>
    public interface IBackendProcessManager : IDisposable
    {
        /// <summary>Gets whether a managed backend process is alive or an existing pipe connection is active.</summary>
        bool IsBackendRunning { get; }
        /// <summary>Gets whether the current desktop instance spawned the backend process itself.</summary>
        bool WasSpawnedByUs { get; }
        /// <summary>Gets the most recent startup error or stderr line reported by the backend.</summary>
        string? LastError { get; }

        /// <summary>Raised when the spawned backend writes a line to stdout.</summary>
        event EventHandler<string>? OutputReceived;
        /// <summary>Raised when the spawned backend writes a line to stderr.</summary>
        event EventHandler<string>? ErrorReceived;
        /// <summary>Raised when a spawned backend process terminates unexpectedly.</summary>
        event EventHandler<int>? BackendExited;

        /// <summary>Connects to an already-running backend or spawns a fresh one and performs IPC handshake.</summary>
        Task<bool> EnsureBackendRunningAsync(CancellationToken cancellationToken = default);
        /// <summary>Disconnects IPC and terminates any backend process spawned by this manager.</summary>
        Task StopBackendAsync();
    }
}

