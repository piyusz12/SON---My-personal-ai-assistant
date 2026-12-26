// SON.Desktop/Services/NamedPipeIpcClient.cs — High-Performance Named Pipe Client with Length Prefix Framing
//
// Architectural role in SON.Desktop:
//   - Implements IIpcClient over a 4-slot NamedPipeClientStream pool (`son_desktop_ipc`) so background polling
//     (telemetry, health, workflow events) does not block interactive chat or approval requests.
//   - Wire framing: 4-byte big-endian unsigned length prefix + UTF-8 JSON envelope (`IpcMessageEnvelope`),
//     rented via ArrayPool<byte>.Shared to minimize GC allocations on frequent polling ticks.
//   - Thread safety: _poolGate bounds concurrency to PoolSize; each PipeSlot has its own IoLock SemaphoreSlim
//     to guarantee strict request/response ordering per pipe stream.
using System;
using System.Buffers;
using System.Buffers.Binary;
using System.Collections.Generic;
using System.IO.Pipes;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using SON.Desktop.Models;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Pooled Named Pipe IPC client communicating with the SON Rust backend via length-prefixed JSON envelopes.
    /// </summary>
    public class NamedPipeIpcClient : IIpcClient
    {
        private readonly string _pipeName;
        private const int MaxMessageSize = 10 * 1024 * 1024; // 10MB safety cap
        private const int PoolSize = 4;
        private static readonly JsonSerializerOptions JsonOptions = new()
        {
            PropertyNameCaseInsensitive = true,
        };

        /// <summary>
        /// Represents one physical Named Pipe connection in the pool along with its dedicated I/O lock
        /// and reusable 4-byte response length header buffer.
        /// </summary>
        private sealed class PipeSlot : IDisposable
        {
            public readonly SemaphoreSlim IoLock = new(1, 1);
            public readonly byte[] RespHeaderBuf = new byte[4];
            public NamedPipeClientStream? Stream;
            public bool Authenticated;

            public bool IsConnected => Stream != null && Stream.IsConnected;

            public void ResetConnection()
            {
                Stream?.Dispose();
                Stream = null;
                Authenticated = false;
            }

            /// <summary>Disposes all pooled pipe slots and the pool semaphore.</summary>
        public void Dispose()
            {
                ResetConnection();
                IoLock.Dispose();
            }
        }

        private readonly PipeSlot[] _slots = new PipeSlot[PoolSize];
        private readonly SemaphoreSlim _poolGate = new(PoolSize, PoolSize);
        private bool _hasPrimaryHandshake;
        private string _requestedUser = "usr_primary";
        private bool _disposed;
        private bool _wasConnected;

        /// <summary>
        /// Initializes a 4-slot IPC pipe pool targeting the specified local Windows Named Pipe name.
        /// </summary>
        public NamedPipeIpcClient(string pipeName = "son_desktop_ipc")
        {
            _pipeName = pipeName;
            for (int i = 0; i < PoolSize; i++)
            {
                _slots[i] = new PipeSlot();
            }
        }

        public bool IsConnected => _slots[0].IsConnected;
        public string? ActiveSessionId { get; private set; }
        public string? ActiveUserId { get; private set; }
        public string? ActiveModel { get; private set; }
        public string? AuthToken { get; set; }

        public event EventHandler<bool>? ConnectionChanged;
        public event EventHandler<string>? ActiveModelChanged;

        private void UpdateActiveModel(string? model)
        {
            if (string.IsNullOrWhiteSpace(model)) return;
            string trimmed = model.Trim();
            if (!string.Equals(ActiveModel, trimmed, StringComparison.Ordinal))
            {
                ActiveModel = trimmed;
                ActiveModelChanged?.Invoke(this, trimmed);
            }
        }

        /// <summary>
        /// Emits <see cref="ConnectionChanged"/> only when the primary connection state actually flips.
        /// </summary>
        private void NotifyConnectionState(bool isConnected)
        {
            if (_wasConnected != isConnected)
            {
                _wasConnected = isConnected;
                ConnectionChanged?.Invoke(this, isConnected);
            }
        }

        /// <summary>
        /// Connects an individual <see cref="PipeSlot"/> stream with a bounded timeout, resetting on failure.
        /// </summary>
        private async Task<bool> ConnectSlotAsync(PipeSlot slot, int timeoutMs, CancellationToken cancellationToken)
        {
            if (slot.IsConnected) return true;

            slot.ResetConnection();
            var stream = new NamedPipeClientStream(".", _pipeName, PipeDirection.InOut, PipeOptions.Asynchronous);
            try
            {
                using var cts = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
                cts.CancelAfter(timeoutMs);
                await stream.ConnectAsync(cts.Token);
                slot.Stream = stream;
                return true;
            }
            catch
            {
                stream.Dispose();
                slot.ResetConnection();
                return false;
            }
        }

        /// <summary>
        /// Connects the primary pipe slot (<c>_slots[0]</c>) and notifies listeners of connection availability.
        /// </summary>
        public async Task<bool> ConnectAsync(CancellationToken cancellationToken = default)
        {
            if (_disposed) return false;
            if (IsConnected) return true;

            var primary = _slots[0];
            await primary.IoLock.WaitAsync(cancellationToken);
            try
            {
                if (primary.IsConnected) return true;

                bool ok = await ConnectSlotAsync(primary, 600, cancellationToken);
                NotifyConnectionState(ok);
                return ok;
            }
            finally
            {
                primary.IoLock.Release();
            }
        }

        /// <summary>
        /// Acquires each slot lock in turn, closes all pooled pipe streams, and clears handshake state.
        /// </summary>
        public async Task DisconnectAsync()
        {
            for (int i = 0; i < PoolSize; i++)
            {
                await _slots[i].IoLock.WaitAsync();
                try
                {
                    _slots[i].ResetConnection();
                }
                finally
                {
                    _slots[i].IoLock.Release();
                }
            }
            _hasPrimaryHandshake = false;
            NotifyConnectionState(false);
        }

        /// <summary>
        /// Reserves a pool slot: handshakes always use slot 0, while regular RPCs prefer an already-connected
        /// idle slot (pass 0) before falling back to any idle or thread-hashed slot (pass 1).
        /// </summary>
        private async Task<PipeSlot?> AcquireSlotAsync(bool preferPrimary, CancellationToken cancellationToken)
        {
            if (preferPrimary)
            {
                await _poolGate.WaitAsync(cancellationToken);
                try
                {
                    await _slots[0].IoLock.WaitAsync(cancellationToken);
                    return _slots[0];
                }
                catch
                {
                    _poolGate.Release();
                    throw;
                }
            }

            await _poolGate.WaitAsync(cancellationToken);
            try
            {
                // First try grabbing any idle already-connected slot without waiting
                for (int pass = 0; pass < 2; pass++)
                {
                    for (int i = 0; i < PoolSize; i++)
                    {
                        var candidate = _slots[i];
                        if (pass == 0 && !candidate.IsConnected) continue;
                        if (await candidate.IoLock.WaitAsync(0, cancellationToken))
                        {
                            return candidate;
                        }
                    }
                }

                // Fallback: await any slot deterministically
                int idx = Environment.CurrentManagedThreadId & (PoolSize - 1);
                await _slots[idx].IoLock.WaitAsync(cancellationToken);
                return _slots[idx];
            }
            catch
            {
                _poolGate.Release();
                throw;
            }
        }

        /// <summary>
        /// Checks whether an IPC response envelope carries a transport error or an ERROR/UNAUTHORIZED payload status.
        /// </summary>
        private static bool IsErrorEnvelope(IpcResponseEnvelope? resp, out string? errorMessage)
        {
            errorMessage = null;
            if (resp == null) return true;
            if (!string.IsNullOrEmpty(resp.Error))
            {
                errorMessage = resp.Error;
                return true;
            }
            if (resp.Payload.ValueKind == JsonValueKind.Object &&
                resp.Payload.TryGetProperty("status", out var st) &&
                st.GetString() is "ERROR" or "UNAUTHORIZED")
            {
                errorMessage = resp.Payload.TryGetProperty("message", out var m)
                    ? m.GetString() ?? st.GetString()
                    : st.GetString();
                return true;
            }
            return false;
        }

        /// <summary>
        /// Releases the slot-level I/O lock and returns its permit to the pool semaphore.
        /// </summary>
        private void ReleaseSlot(PipeSlot slot)
        {
            slot.IoLock.Release();
            _poolGate.Release();
        }

        /// <summary>
        /// Performs one atomic framed request/response exchange on an already-locked <see cref="PipeSlot"/>:
        /// writes the framed request, reads the 4-byte big-endian length header, rents a pooled buffer for the
        /// response body, and deserializes <see cref="IpcResponseEnvelope"/>.
        /// </summary>
        private async Task<IpcResponseEnvelope?> ExchangeOnSlotAsync(
            PipeSlot slot,
            byte[] sendBuf,
            int totalSendLen,
            CancellationToken cancellationToken)
        {
            var stream = slot.Stream;
            if (stream == null || !stream.IsConnected)
            {
                return null;
            }

            byte[]? respPoolBuf = null;
            try
            {
                // 1. Write 4-byte length prefix + JSON payload in a single Named Pipe write
                await stream.WriteAsync(sendBuf.AsMemory(0, totalSendLen), cancellationToken);
                await stream.FlushAsync(cancellationToken);

                // 2. Read length prefix header from response
                int totalRead = 0;
                while (totalRead < 4)
                {
                    int read = await stream.ReadAsync(slot.RespHeaderBuf.AsMemory(totalRead, 4 - totalRead), cancellationToken);
                    if (read == 0) throw new System.IO.EndOfStreamException("Backend pipe closed unexpectedly.");
                    totalRead += read;
                }

                uint rawLength = BinaryPrimitives.ReadUInt32BigEndian(slot.RespHeaderBuf);
                if (rawLength == 0 || rawLength > (uint)MaxMessageSize)
                {
                    throw new InvalidOperationException($"Invalid IPC response length: {rawLength} bytes.");
                }
                int respLength = (int)rawLength;

                // 3. Read payload bytes into pooled buffer and deserialize directly from UTF-8 span
                respPoolBuf = ArrayPool<byte>.Shared.Rent(respLength);
                totalRead = 0;
                while (totalRead < respLength)
                {
                    int read = await stream.ReadAsync(respPoolBuf.AsMemory(totalRead, respLength - totalRead), cancellationToken);
                    if (read == 0) throw new System.IO.EndOfStreamException("Backend pipe closed while reading payload.");
                    totalRead += read;
                }

                return JsonSerializer.Deserialize<IpcResponseEnvelope>(respPoolBuf.AsSpan(0, respLength), JsonOptions);
            }
            finally
            {
                if (respPoolBuf != null)
                {
                    ArrayPool<byte>.Shared.Return(respPoolBuf);
                }
            }
        }

        /// <summary>
        /// Serializes an action + payload into a pooled byte buffer prefixed with a 4-byte big-endian length header.
        /// Caller must return the rented buffer to <see cref="ArrayPool{T}.Shared"/>.
        /// </summary>
        private static byte[] BuildFramedEnvelope(string action, object? payload, out int totalSendLen)
        {
            var envelope = new IpcMessageEnvelope
            {
                Action = action,
                Payload = payload,
            };
            byte[] payloadBytes = JsonSerializer.SerializeToUtf8Bytes(envelope, JsonOptions);
            totalSendLen = 4 + payloadBytes.Length;
            byte[] sendBuf = ArrayPool<byte>.Shared.Rent(totalSendLen);
            BinaryPrimitives.WriteInt32BigEndian(sendBuf.AsSpan(0, 4), payloadBytes.Length);
            payloadBytes.CopyTo(sendBuf.AsSpan(4));
            return sendBuf;
        }

        /// <summary>
        /// Executes an IPC RPC call through the pipe pool, lazily connecting and authenticating secondary slots
        /// once the primary handshake succeeds, and resetting broken slots on transport exceptions.
        /// </summary>
        private async Task<IpcResponseEnvelope?> SendRequestAsync(string action, object? payload, CancellationToken cancellationToken = default)
        {
            if (_disposed) return null;
            bool isHandshake = string.Equals(action, "handshake", StringComparison.Ordinal);
            if (!IsConnected && !await ConnectAsync(cancellationToken))
            {
                return null;
            }

            byte[] sendBuf = BuildFramedEnvelope(action, payload, out int totalSendLen);
            PipeSlot? slot = null;
            try
            {
                slot = await AcquireSlotAsync(isHandshake, cancellationToken);
                if (slot == null) return null;

                if (!slot.IsConnected)
                {
                    bool connected = await ConnectSlotAsync(slot, 600, cancellationToken);
                    if (!connected)
                    {
                        if (ReferenceEquals(slot, _slots[0])) NotifyConnectionState(false);
                        return null;
                    }
                    if (ReferenceEquals(slot, _slots[0])) NotifyConnectionState(true);
                }

                // Ensure any newly opened pooled connection authenticates with the backend before running operations.
                if (!isHandshake && _hasPrimaryHandshake && !slot.Authenticated)
                {
                    byte[] hsBuf = BuildFramedEnvelope("handshake", new HandshakePayload
                    {
                        ClientVersion = "1.0.0",
                        ClientType = "wpf_desktop_pool",
                        RequestedUserId = _requestedUser,
                        AuthToken = AuthToken,
                    }, out int hsLen);
                    try
                    {
                        var hsResp = await ExchangeOnSlotAsync(slot, hsBuf, hsLen, cancellationToken);
                        if (hsResp?.Payload.ValueKind == JsonValueKind.Object &&
                            hsResp.Payload.TryGetProperty("status", out var hsSt) &&
                            string.Equals(hsSt.GetString(), "AUTHENTICATED", StringComparison.Ordinal))
                        {
                            slot.Authenticated = true;
                        }
                        else
                        {
                            slot.ResetConnection();
                            return null;
                        }
                    }
                    finally
                    {
                        ArrayPool<byte>.Shared.Return(hsBuf);
                    }
                }

                var result = await ExchangeOnSlotAsync(slot, sendBuf, totalSendLen, cancellationToken);
                if (isHandshake &&
                    result?.Payload.ValueKind == JsonValueKind.Object &&
                    result.Payload.TryGetProperty("status", out var st) &&
                    string.Equals(st.GetString(), "AUTHENTICATED", StringComparison.Ordinal))
                {
                    slot.Authenticated = true;
                }
                return result;
            }
            catch (Exception)
            {
                slot?.ResetConnection();
                if (ReferenceEquals(slot, _slots[0]) || !IsConnected)
                {
                    NotifyConnectionState(false);
                }
                return null;
            }
            finally
            {
                ArrayPool<byte>.Shared.Return(sendBuf);
                if (slot != null)
                {
                    ReleaseSlot(slot);
                }
            }
        }

        /// <summary>
        /// Authenticates the primary session with the backend and caches session/user/model metadata.
        /// </summary>
        public async Task<HandshakeResult?> HandshakeAsync(string requestedUser = "usr_primary", CancellationToken cancellationToken = default)
        {
            _requestedUser = string.IsNullOrWhiteSpace(requestedUser) ? "usr_primary" : requestedUser;
            var resp = await SendRequestAsync("handshake", new HandshakePayload
            {
                ClientVersion = "1.0.0",
                ClientType = "wpf_desktop",
                RequestedUserId = _requestedUser,
                AuthToken = AuthToken,
            }, cancellationToken);

            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                var result = resp.Payload.Deserialize<HandshakeResult>(JsonOptions);
                if (result != null && result.Status == "AUTHENTICATED")
                {
                    _hasPrimaryHandshake = true;
                    ActiveSessionId = result.SessionId;
                    ActiveUserId = result.UserId;
                    UpdateActiveModel(result.ActiveModel);
                }
                else
                {
                    _hasPrimaryHandshake = false;
                    ActiveSessionId = null;
                    ActiveUserId = null;
                    if (result != null && string.IsNullOrEmpty(result.Error))
                    {
                        result.Error = resp.Error;
                    }
                }
                return result;
            }
            _hasPrimaryHandshake = false;
            ActiveSessionId = null;
            ActiveUserId = null;
            return null;
        }

        /// <summary>
        /// Sends a user prompt to the backend chat pipeline and returns the assistant reply or error details.
        /// </summary>
        public async Task<ChatResult?> SendChatAsync(string prompt, string? conversationId = null, CancellationToken cancellationToken = default)
        {
            var payload = new ChatSendPayload
            {
                Prompt = prompt,
                UserId = ActiveUserId ?? "usr_primary",
                SessionId = ActiveSessionId,
                ConversationId = conversationId ?? "conv_desktop",
            };

            var resp = await SendRequestAsync("chat_send", payload, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                var result = resp.Payload.Deserialize<ChatResult>(JsonOptions);
                if (result != null)
                {
                    if (!string.IsNullOrEmpty(result.SessionId))
                    {
                        ActiveSessionId = result.SessionId;
                    }
                    if (string.IsNullOrEmpty(result.Error))
                    {
                        result.Error = !string.IsNullOrEmpty(resp.Error)
                            ? resp.Error
                            : (result.Status is "UNAUTHORIZED" or "ERROR" ? result.Message : null);
                    }
                }
                return result;
            }
            if (resp != null && !string.IsNullOrEmpty(resp.Error))
            {
                return new ChatResult { Status = "ERROR", Error = resp.Error };
            }
            return null;
        }

        // --- Core Telemetry, Security, Memory, Vision, Voice & Model RPCs ---

        /// <summary>Fetches live CPU/RAM/GPU/disk/uptime telemetry from the backend.</summary>
        public async Task<HardwareTelemetryResult?> GetTelemetryAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("hardware_telemetry", new { }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                return resp.Payload.Deserialize<HardwareTelemetryResult>(JsonOptions);
            }
            return null;
        }

        public async Task<SecurityStatusResult?> GetSecurityStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("security_status", new { }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                return resp.Payload.Deserialize<SecurityStatusResult>(JsonOptions);
            }
            return null;
        }

        public async Task<List<ApprovalItem>> GetPendingApprovalsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("approvals_list", new { }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("approvals", out var approvalsElement))
            {
                var list = approvalsElement.Deserialize<List<ApprovalItem>>(JsonOptions);
                return list ?? new List<ApprovalItem>();
            }
            return new List<ApprovalItem>();
        }

        public async Task<bool> ResolveApprovalAsync(string approvalId, bool approved, string approver = "Dad", CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("approval_resolve", new
            {
                approval_id = approvalId,
                approved = approved,
                decision_by = approver,
            }, cancellationToken);

            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("success", out var successElem))
            {
                return successElem.GetBoolean();
            }
            return false;
        }

        public async Task<List<MemoryFactItem>> GetMemoryFactsAsync(string? category = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("memory_list", new { category = category, limit = 50 }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("facts", out var factsElement))
            {
                var list = factsElement.Deserialize<List<MemoryFactItem>>(JsonOptions);
                return list ?? new List<MemoryFactItem>();
            }
            return new List<MemoryFactItem>();
        }

        public async Task<bool> AddMemoryFactAsync(string fact, string category = "general", CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("memory_add", new { fact = fact, category = category }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var statusElem))
            {
                return statusElem.GetString() == "SUCCESS";
            }
            return false;
        }

        public async Task<bool> DeleteMemoryFactAsync(int factId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("memory_delete", new { id = factId }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var statusElem))
            {
                return statusElem.GetString() == "SUCCESS";
            }
            return false;
        }

        public async Task<string?> AnalyzeVisionAsync(string imagePath, string prompt, string mode = "general", CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("vision_analyze", new
            {
                image_path = imagePath,
                prompt = prompt,
                mode = mode,
            }, cancellationToken);

            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                if (resp.Payload.TryGetProperty("analysis", out var analysisElem))
                {
                    return analysisElem.GetString();
                }
                if (resp.Payload.TryGetProperty("message", out var msgElem))
                {
                    return msgElem.GetString();
                }
            }
            return null;
        }

        public async Task<(bool Success, string Output)> ExecuteTaskCommandAsync(string command, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("task_execute", new { command = command }, cancellationToken);
            return ExtractCommandOutcome(resp);
        }

        public async Task<(bool Success, string Output)> RunAutomationAsync(string automationId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("automation_run", new { id = automationId }, cancellationToken);
            return ExtractCommandOutcome(resp);
        }

        public async Task<(bool Success, string Transcript, string Response)> VoiceListenAsync(int maxSeconds = 8, CancellationToken cancellationToken = default)
        {
            var res = await VoiceListenAdvancedAsync(maxSeconds, null, null, null, speakResponse: true, agentMode: "task", autoChat: true, cancellationToken);
            return (res.Success, res.Transcript, res.Response);
        }

        public async Task<VoiceListenOutcomeDto> VoiceListenAdvancedAsync(
            int maxSeconds = 8,
            string? language = null,
            string? inputDevice = null,
            string? outputDevice = null,
            bool speakResponse = true,
            string agentMode = "task",
            bool autoChat = true,
            CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("voice_listen", new
            {
                max_secs = maxSeconds,
                auto_chat = autoChat,
                speak_response = speakResponse,
                language,
                input_device = inputDevice,
                output_device = outputDevice,
                agent_mode = agentMode,
            }, cancellationToken);

            if (IsErrorEnvelope(resp, out var errMsg))
            {
                return new VoiceListenOutcomeDto
                {
                    Success = false,
                    Response = errMsg ?? "Voice request failed.",
                };
            }
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                bool ok = resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS";
                string transcript = resp.Payload.TryGetProperty("transcript", out var tr) ? (tr.GetString() ?? string.Empty) : string.Empty;
                string engine = resp.Payload.TryGetProperty("engine", out var eng) ? (eng.GetString() ?? string.Empty) : string.Empty;
                double sttMs = resp.Payload.TryGetProperty("stt_ms", out var sm) && sm.TryGetDouble(out var d) ? d : 0;
                string reply = string.Empty;
                if (resp.Payload.TryGetProperty("chat", out var ch) && ch.ValueKind == JsonValueKind.Object && ch.TryGetProperty("response_text", out var rt))
                {
                    reply = rt.GetString() ?? string.Empty;
                }
                else if (!ok && resp.Payload.TryGetProperty("message", out var msg))
                {
                    reply = msg.GetString() ?? string.Empty;
                }
                string spokenBackend = string.Empty;
                string? fallbackWarning = null;
                if (resp.Payload.TryGetProperty("spoken", out var sp) && sp.ValueKind == JsonValueKind.Object)
                {
                    if (sp.TryGetProperty("backend", out var sb))
                    {
                        spokenBackend = sb.GetString() ?? string.Empty;
                    }
                    if (sp.TryGetProperty("fallback_warning", out var fw) && fw.ValueKind == JsonValueKind.String)
                    {
                        fallbackWarning = fw.GetString();
                    }
                }
                return new VoiceListenOutcomeDto
                {
                    Success = ok,
                    Transcript = transcript,
                    Response = reply,
                    Engine = engine,
                    SpokenBackend = spokenBackend,
                    FallbackWarning = fallbackWarning,
                    DurationMs = sttMs,
                };
            }
            return new VoiceListenOutcomeDto
            {
                Success = false,
                Response = resp?.Error ?? "Voice request failed.",
            };
        }

        public async Task<bool> VoiceStopAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("voice_stop", new { }, cancellationToken);
            return resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS";
        }

        public async Task<bool> SetActiveModelAsync(string modelName, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("model_set", new { model = modelName }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS")
            {
                string updated = resp.Payload.TryGetProperty("active_model", out var am) && am.ValueKind == JsonValueKind.String
                    ? (am.GetString() ?? modelName)
                    : modelName;
                UpdateActiveModel(updated);
                return true;
            }
            return false;
        }

        public async Task<(bool Enabled, string PrivacyMode, int DeviceCount)> GetCameraStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("camera_status", new { }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                bool enabled = resp.Payload.TryGetProperty("camera_enabled", out var en) && en.GetBoolean();
                string mode = resp.Payload.TryGetProperty("privacy_mode", out var pm) ? (pm.GetString() ?? "Disabled") : "Disabled";
                int count = resp.Payload.TryGetProperty("device_count", out var dc) ? dc.GetInt32() : 0;
                return (enabled, mode, count);
            }
            return (false, "Disabled", 0);
        }

        public async Task<bool> SetCameraEnabledAsync(bool enabled, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync(enabled ? "camera_enable" : "camera_disable", new { }, cancellationToken);
            return resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS";
        }

        // --- SON V4 Durable Workflow RPCs ---

        /// <summary>Lists persisted workflows with optional state filtering.</summary>
        public async Task<WorkflowListResultDto?> ListWorkflowsAsync(string? stateFilter = null, int limit = 50, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.list", new { schema_version = "1.0", state = stateFilter, limit }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try
                {
                    return resp.Payload.Deserialize<WorkflowListResultDto>(JsonOptions);
                }
                catch { }
            }
            return null;
        }

        public async Task<WorkflowDetailDto?> CreateWorkflowAsync(string objective, bool autoPlan = true, bool autoExecute = false, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.create", new
            {
                schema_version = "1.0",
                objective,
                user_id = ActiveUserId ?? "usr_primary",
                session_id = ActiveSessionId,
                auto_plan = autoPlan,
                auto_execute = autoExecute
            }, cancellationToken);
            return ParseWorkflowDetail(resp);
        }

        public async Task<WorkflowDetailDto?> PlanWorkflowAsync(string workflowId, bool autoExecute = false, bool isRevision = false, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.plan", new
            {
                schema_version = "1.0",
                workflow_id = workflowId,
                actor = ActiveUserId ?? "usr_primary",
                auto_execute = autoExecute,
                is_revision = isRevision
            }, cancellationToken);
            return ParseWorkflowDetail(resp);
        }

        public async Task<WorkflowDetailDto?> GetWorkflowAsync(string workflowId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.get", new { schema_version = "1.0", workflow_id = workflowId }, cancellationToken);
            return ParseWorkflowDetail(resp);
        }

        public async Task<WorkflowDetailDto?> ApproveWorkflowStepAsync(string workflowId, string approvalId, bool autoResume = true, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.approve", new
            {
                schema_version = "1.0",
                workflow_id = workflowId,
                approval_id = approvalId,
                decision_by = ActiveUserId ?? "usr_primary",
                session_id = ActiveSessionId,
                auto_resume = autoResume
            }, cancellationToken);
            return ParseWorkflowDetail(resp);
        }

        public async Task<WorkflowDetailDto?> RejectWorkflowStepAsync(string workflowId, string approvalId, string? reason = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.reject", new
            {
                schema_version = "1.0",
                workflow_id = workflowId,
                approval_id = approvalId,
                decision_by = ActiveUserId ?? "usr_primary",
                reason
            }, cancellationToken);
            return ParseWorkflowDetail(resp);
        }

        public async Task<WorkflowDetailDto?> PauseWorkflowAsync(string workflowId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.pause", new { schema_version = "1.0", workflow_id = workflowId, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return ParseWorkflowDetail(resp);
        }

        public async Task<WorkflowDetailDto?> ResumeWorkflowAsync(string workflowId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.resume", new { schema_version = "1.0", workflow_id = workflowId, actor = ActiveUserId ?? "usr_primary", wait = false }, cancellationToken);
            return ParseWorkflowDetail(resp);
        }

        public async Task<WorkflowDetailDto?> CancelWorkflowAsync(string workflowId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.cancel", new { schema_version = "1.0", workflow_id = workflowId, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return ParseWorkflowDetail(resp);
        }

        public async Task<WorkflowDetailDto?> RetryWorkflowStepAsync(string workflowId, string stepId, bool autoResume = true, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.retry_step", new
            {
                schema_version = "1.0",
                workflow_id = workflowId,
                step_id = stepId,
                actor = ActiveUserId ?? "usr_primary",
                auto_resume = autoResume
            }, cancellationToken);
            return ParseWorkflowDetail(resp);
        }

        public async Task<List<WorkflowEventDto>> GetWorkflowEventsAsync(string workflowId, long sinceSeq = 0, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.get_events", new { schema_version = "1.0", workflow_id = workflowId, since_seq = sinceSeq, limit = 250 }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("events", out var evArr))
            {
                try
                {
                    return evArr.Deserialize<List<WorkflowEventDto>>(JsonOptions) ?? new();
                }
                catch { }
            }
            return new();
        }

        // --- SON V4.1 Browser & Computer Use RPCs ---

        /// <summary>Retrieves active browser sessions, window actions, and safety bounds for Computer Use.</summary>
        public async Task<ComputerUseStatusDto?> GetComputerUseStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("computer.get_status", new { schema_version = "1.0", actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try
                {
                    return resp.Payload.Deserialize<ComputerUseStatusDto>(JsonOptions);
                }
                catch { }
            }
            return null;
        }

        public async Task<List<BrowserTabDto>> ListBrowserTabsAsync(string sessionId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("browser.list_tabs", new { schema_version = "1.0", session_id = sessionId, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("tabs", out var tabsArr))
            {
                try
                {
                    return tabsArr.Deserialize<List<BrowserTabDto>>(JsonOptions) ?? new();
                }
                catch { }
            }
            return new();
        }

        public async Task<PageObservationDto?> InspectBrowserTabAsync(string sessionId, string? tabId = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("browser.inspect_tab", new { schema_version = "1.0", session_id = sessionId, tab_id = tabId, max_text_chars = 2500, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("observation", out var obsElem))
            {
                try
                {
                    return obsElem.Deserialize<PageObservationDto>(JsonOptions);
                }
                catch { }
            }
            return null;
        }

        public async Task<bool> CloseBrowserSessionAsync(string sessionId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("browser.close_session", new { schema_version = "1.0", session_id = sessionId, clear_profile_data = false, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("closed", out var cl) && cl.GetBoolean();
        }

        public async Task<WindowInspectionReportDto?> InspectWindowAsync(string windowQuery, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("computer.inspect_window", new { schema_version = "1.0", window_query = windowQuery, max_elements = 25, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("inspection", out var inspElem))
            {
                try
                {
                    return inspElem.Deserialize<WindowInspectionReportDto>(JsonOptions);
                }
                catch { }
            }
            return null;
        }

        public async Task<ComputerCaptureResultDto?> CaptureWindowAsync(string windowQuery, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("computer.capture", new { schema_version = "1.0", window_query = windowQuery, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try
                {
                    return resp.Payload.Deserialize<ComputerCaptureResultDto>(JsonOptions);
                }
                catch { }
            }
            return null;
        }

        // --- SON V4.2 Background Automation & Scheduler RPCs ---

        /// <summary>Retrieves automation engine status, routines, active runs, and notification preferences.</summary>
        public async Task<AutomationStatusResponseDto?> GetAutomationCenterStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("automation.get_status", new { schema_version = "1.0", actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<AutomationStatusResponseDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<List<BackgroundRoutineDto>> ListBackgroundRoutinesAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("routine.list", new { schema_version = "1.0", actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("routines", out var arr))
            {
                try { return arr.Deserialize<List<BackgroundRoutineDto>>(JsonOptions) ?? new(); } catch { }
            }
            return new();
        }

        public async Task<BackgroundRoutineDto?> CreateBackgroundRoutineAsync(object routineSpec, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("routine.create", new { schema_version = "1.0", routine = routineSpec, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return ParseRoutine(resp);
        }

        public async Task<BackgroundRoutineDto?> UpdateBackgroundRoutineAsync(string routineId, object patchSpec, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("routine.update", new { schema_version = "1.0", routine_id = routineId, patch = patchSpec, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return ParseRoutine(resp);
        }

        public async Task<bool> DeleteBackgroundRoutineAsync(string routineId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("routine.delete", new { schema_version = "1.0", routine_id = routineId, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("deleted", out var del) && del.GetBoolean();
        }

        public async Task<BackgroundRoutineDto?> SetRoutineLifecycleAsync(string routineId, string action, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync(action, new { schema_version = "1.0", routine_id = routineId, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return ParseRoutine(resp);
        }

        public async Task<BackgroundRoutineDto?> DuplicateRoutineAsync(string routineId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("routine.duplicate", new { schema_version = "1.0", routine_id = routineId, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return ParseRoutine(resp);
        }

        public async Task<RoutineRunDto?> RunRoutineNowAsync(string routineId, bool wait = true, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("routine.run_now", new { schema_version = "1.0", routine_id = routineId, wait, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return ParseRoutineRun(resp);
        }

        public async Task<List<RoutineRunDto>> GetRoutineRunsAsync(string? routineId = null, int limit = 40, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("routine.get_runs", new { schema_version = "1.0", routine_id = routineId, limit, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("runs", out var arr))
            {
                try { return arr.Deserialize<List<RoutineRunDto>>(JsonOptions) ?? new(); } catch { }
            }
            return new();
        }

        public async Task<List<RoutineEventDto>> GetRoutineEventsAsync(string routineId, long sinceId = 0, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("routine.get_events", new { schema_version = "1.0", routine_id = routineId, since_id = sinceId, limit = 100, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("events", out var arr))
            {
                try { return arr.Deserialize<List<RoutineEventDto>>(JsonOptions) ?? new(); } catch { }
            }
            return new();
        }

        public async Task<RoutineRunDto?> ApproveRoutineRunAsync(string routineId, string runId, string approvalId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("routine.approve", new { schema_version = "1.0", routine_id = routineId, run_id = runId, approval_id = approvalId, auto_resume = true, decision_by = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return ParseRoutineRun(resp);
        }

        public async Task<RoutineRunDto?> RejectRoutineRunAsync(string routineId, string runId, string approvalId, string? reason = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("routine.reject", new { schema_version = "1.0", routine_id = routineId, run_id = runId, approval_id = approvalId, reason, decision_by = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return ParseRoutineRun(resp);
        }

        public async Task<AutomationEngineStatusDto?> GlobalAutomationControlAsync(string action, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync(action, new { schema_version = "1.0", actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("automation_status", out var st))
            {
                try { return st.Deserialize<AutomationEngineStatusDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<bool> SetNotificationPreferencesAsync(NotificationPreferencesDto prefs, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("automation.set_preferences", new { schema_version = "1.0", preferences = prefs, actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            return resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS";
        }

        // --- SON V4.4 Adaptive Runtime & V4.5 Self-Healing Diagnostics RPCs ---

        /// <summary>Retrieves current adaptive resource governor mode and runtime metrics.</summary>
        public async Task<RuntimeStatusDto?> GetRuntimeStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("runtime.get_status", new { }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<RuntimeStatusDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<RuntimeStatusDto?> SetRuntimeModeAsync(string mode, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("runtime.set_mode", new { mode }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<RuntimeStatusDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<SystemHealthResponseDto?> GetSystemHealthAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("system.health", new { }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<SystemHealthResponseDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<DiagnosticsSnapshotDto?> GetSystemDiagnosticsAsync(int limit = 100, string? category = null, string? component = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("system.diagnostics", new { limit, category, component }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("diagnostics", out var diagEl))
            {
                try { return diagEl.Deserialize<DiagnosticsSnapshotDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<bool> ClearDiagnosticsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("system.diagnostics.clear", new { }, cancellationToken);
            return resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("cleared", out var c) && c.GetBoolean();
        }

        public async Task<(bool Success, string Message)> RecoverSubsystemAsync(string component, bool confirmed, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("system.recovery_action", new { component, confirmed }, cancellationToken);
            if (resp == null) return (false, "Backend IPC unavailable.");
            if (!string.IsNullOrEmpty(resp.Error)) return (false, resp.Error);
            if (resp.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS")
            {
                return (true, $"Safe recovery action completed for '{component}'.");
            }
            return (false, ExtractCommandOutcome(resp).Output);
        }

        public async Task<DiagnosticBundlePreviewDto?> PreviewSupportBundleAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("diagnostics.preview_bundle", new { }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("preview", out var p))
            {
                try { return p.Deserialize<DiagnosticBundlePreviewDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<(bool Success, string Message, string? Path, string? Sha256)> ExportSupportBundleAsync(string path, bool confirmed, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("diagnostics.export_bundle", new { path, confirmed }, cancellationToken);
            if (resp == null) return (false, "Backend IPC unavailable.", null, null);
            if (!string.IsNullOrEmpty(resp.Error)) return (false, resp.Error, null, null);
            if (resp.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS")
            {
                string? saved = resp.Payload.TryGetProperty("path", out var pEl) ? pEl.GetString() : path;
                string? sha = resp.Payload.TryGetProperty("manifest_sha256", out var sEl) ? sEl.GetString() : null;
                return (true, "Diagnostic bundle exported with SHA-256 checksums.", saved, sha);
            }
            return (false, ExtractCommandOutcome(resp).Output, null, null);
        }

        // --- SON V4.6 Model & Voice Hardware Discovery RPCs ---

        /// <summary>Lists locally available LLM models and updates <see cref="ActiveModel"/>.</summary>
        public async Task<ModelListResultDto?> ListModelsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("model_list", new { }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try
                {
                    var res = resp.Payload.Deserialize<ModelListResultDto>(JsonOptions);
                    if (res != null && !string.IsNullOrWhiteSpace(res.ActiveModel))
                    {
                        UpdateActiveModel(res.ActiveModel);
                    }
                    return res;
                }
                catch { }
            }
            return null;
        }

        public async Task<VoiceDevicesResultDto?> GetVoiceDevicesAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("voice_devices", new { }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<VoiceDevicesResultDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<SttCapabilitiesResultDto?> GetSttCapabilitiesAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("stt_capabilities", new { }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<SttCapabilitiesResultDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<(bool Success, string Backend, bool Interrupted)> VoiceSpeakAsync(string text, CancellationToken cancellationToken = default)
        {
            var (ok, backend, intr, _) = await VoiceSpeakWithOptionsAsync(text, null, null, cancellationToken);
            return (ok, backend, intr);
        }

        public async Task<(bool Success, string Backend, bool Interrupted, string? FallbackWarning)> VoiceSpeakWithOptionsAsync(
            string text,
            string? language = null,
            string? outputDevice = null,
            CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("voice_speak", new
            {
                text,
                language,
                output_device = outputDevice,
            }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                bool ok = resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS";
                string backend = resp.Payload.TryGetProperty("backend", out var b) ? (b.GetString() ?? "local") : "local";
                bool interrupted = resp.Payload.TryGetProperty("interrupted", out var intr) && intr.GetBoolean();
                string? warning = resp.Payload.TryGetProperty("fallback_warning", out var fw) && fw.ValueKind == JsonValueKind.String
                    ? fw.GetString()
                    : null;
                return (ok, backend, interrupted, warning);
            }
            return (false, resp?.Error ?? "unavailable", false, null);
        }

        public async Task<BrowserSessionDto?> CreateBrowserSessionAsync(string? preferredBrowser = null, bool headless = false, string? profileName = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("browser.create_session", new
            {
                schema_version = "1.0",
                actor = ActiveUserId ?? "usr_primary",
                preferred_browser = preferredBrowser,
                headless,
                persistent_profile_name = profileName
            }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("session", out var sess))
            {
                try { return sess.Deserialize<BrowserSessionDto>(JsonOptions); } catch { }
            }
            return null;
        }

        // --- SON V4.7 Python Extensions Runtime RPCs ---

        public async Task<PythonRuntimeSnapshotDto?> GetPythonStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("python.status", new { }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object
                && resp.Payload.TryGetProperty("snapshot", out var snap))
            {
                try { return snap.Deserialize<PythonRuntimeSnapshotDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<PythonRuntimeSnapshotDto?> RefreshPythonRuntimeAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("python.refresh", new { }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object
                && resp.Payload.TryGetProperty("snapshot", out var snap))
            {
                try { return snap.Deserialize<PythonRuntimeSnapshotDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<(bool Success, PythonWorkerSummaryDto? Worker, string Message)> ControlPythonWorkerAsync(string workerId, string action, CancellationToken cancellationToken = default)
        {
            string ipcAction = action switch
            {
                "start" => "python.worker.start",
                "stop" => "python.worker.stop",
                "enable" => "python.worker.enable",
                "disable" => "python.worker.disable",
                _ => $"python.worker.{action}"
            };
            var resp = await SendRequestAsync(ipcAction, new { worker_id = workerId }, cancellationToken);
            if (!IsErrorEnvelope(resp, out string? err) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                PythonWorkerSummaryDto? worker = null;
                if (resp.Payload.TryGetProperty("worker", out var wEl))
                {
                    try { worker = wEl.Deserialize<PythonWorkerSummaryDto>(JsonOptions); } catch { }
                }
                return (true, worker, $"Worker '{workerId}' {action} succeeded.");
            }
            return (false, null, err ?? $"Worker '{workerId}' {action} failed.");
        }

        public async Task<PythonWorkerInspectDto?> InspectPythonWorkerAsync(string workerId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("python.worker.inspect", new { worker_id = workerId }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<PythonWorkerInspectDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<PythonEnvironmentCheckDto?> CheckPythonEnvironmentAsync(string? workerId = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("python.env.check", new { worker_id = workerId }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object
                && resp.Payload.TryGetProperty("environment", out var envEl))
            {
                try { return envEl.Deserialize<PythonEnvironmentCheckDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<(string? SdkDocPath, string? ReadmePath)> GetPythonDocsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("python.docs.open", new { }, cancellationToken);
            if (!IsErrorEnvelope(resp, out _) && resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                string? sdk = resp.Payload.TryGetProperty("sdk_doc_path", out var s) ? s.GetString() : null;
                string? readme = resp.Payload.TryGetProperty("python_readme_path", out var r) ? r.GetString() : null;
                return (sdk, readme);
            }
            return (null, null);
        }

        public async Task<(bool Success, string Output, double DurationMs)> InvokePythonWorkerAsync(
            string workerId,
            string operation,
            object args,
            CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("python.worker.invoke", new
            {
                worker_id = workerId,
                operation,
                args,
                user_id = ActiveUserId ?? "usr_primary",
                session_id = ActiveSessionId,
            }, cancellationToken);

            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                double dur = resp.Payload.TryGetProperty("duration_ms", out var d) && d.ValueKind == JsonValueKind.Number
                    ? d.GetDouble()
                    : 0;
                if (IsSuccessStatus(resp) && resp.Payload.TryGetProperty("result", out var resEl))
                {
                    string pretty = JsonSerializer.Serialize(resEl, new JsonSerializerOptions { WriteIndented = true });
                    return (true, pretty, dur);
                }
                return (false, ExtractError(resp), dur);
            }
            return (false, resp?.Error ?? "Python worker IPC request failed.", 0);
        }

        private static BackgroundRoutineDto? ParseRoutine(IpcResponseEnvelope? resp)
        {
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("routine", out var r))
            {
                try { return r.Deserialize<BackgroundRoutineDto>(JsonOptions); } catch { }
            }
            return null;
        }

        private static RoutineRunDto? ParseRoutineRun(IpcResponseEnvelope? resp)
        {
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("run", out var r))
            {
                try { return r.Deserialize<RoutineRunDto>(JsonOptions); } catch { }
            }
            return null;
        }

        /// <summary>Extracts a <see cref="WorkflowDetailDto"/> or synthesizes an ERROR DTO from transport/payload errors.</summary>
        private static WorkflowDetailDto? ParseWorkflowDetail(IpcResponseEnvelope? resp)
        {
            if (resp == null) return null;
            if (!string.IsNullOrEmpty(resp.Error) && resp.Payload.ValueKind != JsonValueKind.Object)
            {
                return new WorkflowDetailDto { Status = "ERROR", ErrorMessage = resp.Error };
            }
            if (resp.Payload.ValueKind == JsonValueKind.Object)
            {
                try
                {
                    var dto = resp.Payload.Deserialize<WorkflowDetailDto>(JsonOptions);
                    if (dto != null)
                    {
                        dto.ErrorMessage = resp.Error;
                        if (string.IsNullOrEmpty(dto.ErrorMessage) && resp.Payload.TryGetProperty("message", out var m) && dto.Status == "ERROR")
                        {
                            dto.ErrorMessage = m.GetString();
                        }
                        return dto;
                    }
                }
                catch { }
            }
            return new WorkflowDetailDto { Status = "ERROR", ErrorMessage = resp.Error ?? "Failed to parse workflow response." };
        }

        /// <summary>Extracts normalized <c>(Success, Output)</c> fields from legacy task/automation/recovery responses.</summary>
        private static (bool Success, string Output) ExtractCommandOutcome(IpcResponseEnvelope? resp)
        {
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                bool ok = resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS";
                if (resp.Payload.TryGetProperty("output", out var outElem))
                {
                    return (ok, outElem.GetString() ?? string.Empty);
                }
                if (resp.Payload.TryGetProperty("message", out var msgElem))
                {
                    return (ok, msgElem.GetString() ?? string.Empty);
                }
            }
            return (false, resp?.Error ?? "Backend IPC unavailable or rejected command.");
        }

        // -------------------------------------------------------------------
        // SON V5.0 Platform IPC Methods (Profiles, Providers, Connectors, Skills, Memory)
        // -------------------------------------------------------------------

        public async Task<ChatResult?> SendChatV5Async(
            string prompt,
            string? conversationId = null,
            string? agentMode = null,
            string? operatingMode = null,
            string? providerId = null,
            bool cloudConfirmed = false,
            CancellationToken cancellationToken = default)
        {
            var payload = new ChatSendPayload
            {
                Prompt = prompt,
                UserId = ActiveUserId ?? "usr_primary",
                SessionId = ActiveSessionId,
                ConversationId = conversationId ?? "conv_desktop",
                AgentMode = agentMode,
                OperatingMode = operatingMode,
                ProviderId = providerId,
                CloudConfirmed = cloudConfirmed ? true : null,
            };
            var resp = await SendRequestAsync("chat_send", payload, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                var result = resp.Payload.Deserialize<ChatResult>(JsonOptions);
                if (result != null)
                {
                    if (string.IsNullOrEmpty(result.Error) && !string.IsNullOrEmpty(resp.Error))
                        result.Error = resp.Error;
                    return result;
                }
            }
            return resp?.Error != null ? new ChatResult { Status = "error", Error = resp.Error } : null;
        }

        public async Task<ChatResult?> SendChatV5StreamAsync(
            string prompt,
            string? conversationId,
            string? agentMode,
            string? operatingMode,
            string? providerId,
            bool cloudConfirmed,
            Action<ChatStreamWireEventDto> onEvent,
            CancellationToken cancellationToken = default)
        {
            var payload = new ChatSendPayload
            {
                Prompt = prompt,
                UserId = ActiveUserId ?? "usr_primary",
                SessionId = ActiveSessionId,
                ConversationId = conversationId ?? "conv_desktop",
                AgentMode = agentMode,
                OperatingMode = operatingMode,
                ProviderId = providerId,
                CloudConfirmed = cloudConfirmed ? true : null,
            };

            var startResp = await SendRequestAsync("chat_stream_start", payload, cancellationToken);
            if (startResp?.Payload.ValueKind != JsonValueKind.Object)
            {
                return await SendChatV5Async(prompt, conversationId, agentMode, operatingMode, providerId, cloudConfirmed, cancellationToken);
            }

            string? streamId = startResp.Payload.TryGetProperty("stream_id", out var sidEl) ? sidEl.GetString() : null;
            if (string.IsNullOrEmpty(streamId))
            {
                return startResp.Payload.Deserialize<ChatResult>(JsonOptions);
            }

            try
            {
                while (true)
                {
                    cancellationToken.ThrowIfCancellationRequested();
                    var pollResp = await SendRequestAsync("chat_stream_next", new { stream_id = streamId, timeout_ms = 250 }, cancellationToken);
                    if (pollResp?.Payload.ValueKind != JsonValueKind.Object)
                    {
                        return new ChatResult
                        {
                            Status = "ERROR",
                            Error = pollResp?.Error ?? "Lost IPC connection during streaming.",
                        };
                    }

                    var batch = pollResp.Payload.Deserialize<ChatStreamNextDto>(JsonOptions);
                    if (batch == null)
                    {
                        return new ChatResult { Status = "ERROR", Error = "Malformed chat_stream_next payload." };
                    }

                    foreach (var ev in batch.Events)
                    {
                        onEvent(ev);
                    }

                    if (batch.Done)
                    {
                        return batch.FinalResponse ?? new ChatResult { Status = "SUCCESS" };
                    }
                }
            }
            catch (OperationCanceledException)
            {
                using var cancelCts = new CancellationTokenSource(TimeSpan.FromSeconds(3));
                try { await CancelChatStreamAsync(streamId, cancelCts.Token); } catch { }
                throw;
            }
        }

        public async Task<bool> CancelChatStreamAsync(string streamId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("chat_stream_cancel", new { stream_id = streamId }, cancellationToken);
            return resp?.Payload.ValueKind == JsonValueKind.Object
                && resp.Payload.TryGetProperty("cancelled", out var c)
                && c.ValueKind == JsonValueKind.True;
        }

        public async Task<ProfileListResultDto?> ListProfilesAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("profile.list", new { }, cancellationToken);
            return DeserializePayload<ProfileListResultDto>(resp);
        }

        public async Task<ProfileRecordDto?> GetActiveProfileAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("profile.get_active", new { }, cancellationToken);
            return DeserializeNested<ProfileRecordDto>(resp, "profile");
        }

        public async Task<ProfileRecordDto?> CreateProfileAsync(string assistantName, string ownerDisplayName, string preset, string operatingMode, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("profile.create", new
            {
                assistant_name = assistantName,
                owner_display_name = ownerDisplayName,
                personality_preset = preset,
                operating_mode = operatingMode,
                activate = true
            }, cancellationToken);
            return DeserializeNested<ProfileRecordDto>(resp, "profile");
        }

        public async Task<ProfileRecordDto?> SwitchProfileAsync(string profileId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("profile.switch", new { profile_id = profileId }, cancellationToken);
            return DeserializeNested<ProfileRecordDto>(resp, "profile");
        }

        public async Task<ProfileRecordDto?> RenameAssistantAsync(string name, List<string>? aliases = null, string? profileId = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("profile.rename_assistant", new
            {
                profile_id = profileId,
                name,
                aliases
            }, cancellationToken);
            return DeserializeNested<ProfileRecordDto>(resp, "profile");
        }

        public async Task<ProfileRecordDto?> UpdateOnboardingAsync(object payload, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("onboarding.update", payload, cancellationToken);
            return DeserializeNested<ProfileRecordDto>(resp, "profile");
        }

        public async Task<ProfileRecordDto?> UpdatePrivacyAsync(object payload, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("privacy.update", payload, cancellationToken);
            return DeserializeNested<ProfileRecordDto>(resp, "profile");
        }

        public async Task<(bool Success, string? ExportPath, string Message)> ExportProfileAsync(string? profileId = null, string? destinationPath = null, bool confirmed = true, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("profile.export", new
            {
                profile_id = profileId,
                destination_path = destinationPath,
                confirmed
            }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && IsSuccessStatus(resp))
            {
                string? exp = resp.Payload.TryGetProperty("export_path", out var p) ? p.GetString() : null;
                return (true, exp, $"Exported non-secret profile to {exp}");
            }
            return (false, null, ExtractError(resp));
        }

        public async Task<(bool Success, string Message)> DeleteProfileAsync(string profileId, bool confirmed = true, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("profile.delete", new { profile_id = profileId, confirmed }, cancellationToken);
            return IsSuccessStatus(resp)
                ? (true, "Profile deleted cleanly.")
                : (false, ExtractError(resp));
        }

        public async Task<ProviderListResultDto?> ListProvidersAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("provider.list", new { }, cancellationToken);
            return DeserializePayload<ProviderListResultDto>(resp);
        }

        public async Task<ProviderConfigDto?> UpsertProviderAsync(ProviderConfigDto config, string? apiKey = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("provider.upsert", new { config, api_key = apiKey }, cancellationToken);
            return DeserializeNested<ProviderConfigDto>(resp, "provider");
        }

        public async Task<bool> SetActiveProviderAsync(string providerId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("provider.set_active", new { provider_id = providerId }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<bool> SetTaskRouteAsync(string taskRole, string? providerId, string? model, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("provider.set_task_route", new { task_role = taskRole, provider_id = providerId, model }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<ProviderHealthReportDto?> TestProviderAsync(string providerId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("provider.test", new { provider_id = providerId }, cancellationToken);
            return DeserializeNested<ProviderHealthReportDto>(resp, "report");
        }

        public async Task<bool> ClearProviderKeyAsync(string providerId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("provider.clear_key", new { provider_id = providerId }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<bool> RemoveProviderAsync(string providerId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("provider.remove", new { provider_id = providerId }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<List<ProviderUsageStatsDto>> GetUsageSnapshotAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("usage.snapshot", new { }, cancellationToken);
            var list = new List<ProviderUsageStatsDto>();
            if (resp?.Payload.ValueKind == JsonValueKind.Object &&
                resp.Payload.TryGetProperty("usage", out var u) &&
                u.TryGetProperty("providers", out var p) &&
                p.ValueKind == JsonValueKind.Object)
            {
                foreach (var prop in p.EnumerateObject())
                {
                    try
                    {
                        var item = prop.Value.Deserialize<ProviderUsageStatsDto>(JsonOptions);
                        if (item != null) list.Add(item);
                    }
                    catch { }
                }
            }
            return list;
        }

        public async Task<List<ConnectorSummaryDto>> ListConnectorsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("connector.list", new { }, cancellationToken);
            return DeserializeNested<List<ConnectorSummaryDto>>(resp, "connectors") ?? new List<ConnectorSummaryDto>();
        }

        public async Task<ConnectorSummaryDto?> ConfigureConnectorAsync(ConnectorSummaryDto cfg, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("connector.configure", new { config = cfg }, cancellationToken);
            return DeserializeNested<ConnectorSummaryDto>(resp, "connector");
        }

        public async Task<OAuthPkceBeginDto?> BeginConnectorOAuthAsync(string connectorId, string? clientId, string redirectUri, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("connector.oauth_begin", new { connector_id = connectorId, client_id = clientId, redirect_uri = redirectUri }, cancellationToken);
            return DeserializeNested<OAuthPkceBeginDto>(resp, "pkce");
        }

        public async Task<OAuthPkceBeginDto?> BeginConnectorLoopbackOAuthAsync(string connectorId, string? clientId, int timeoutSecs = 180, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("connector.oauth_begin", new { connector_id = connectorId, client_id = clientId, use_loopback = true, timeout_secs = timeoutSecs }, cancellationToken);
            return DeserializeNested<OAuthPkceBeginDto>(resp, "pkce");
        }

        public async Task<(OAuthLoopbackStatusDto? Loopback, ConnectorSummaryDto? Connector)> GetConnectorOAuthStatusAsync(string connectorId, string sessionId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("connector.oauth_status", new { connector_id = connectorId, session_id = sessionId }, cancellationToken);
            return (DeserializeNested<OAuthLoopbackStatusDto>(resp, "loopback"), DeserializeNested<ConnectorSummaryDto>(resp, "connector"));
        }

        public async Task<ConnectorSummaryDto?> CompleteConnectorOAuthAsync(string connectorId, string? clientId, string code, string state, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("connector.oauth_complete", new { connector_id = connectorId, client_id = clientId, code, state }, cancellationToken);
            return DeserializeNested<ConnectorSummaryDto>(resp, "connector");
        }

        public async Task<ConnectorSummaryDto?> SetConnectorTokenAsync(string connectorId, string token, string? accountLabel = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("connector.set_token", new { connector_id = connectorId, token, account_label = accountLabel }, cancellationToken);
            return DeserializeNested<ConnectorSummaryDto>(resp, "connector");
        }

        public async Task<(bool Connected, string Message)> TestConnectorAsync(string connectorId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("connector.test", new { connector_id = connectorId }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && IsSuccessStatus(resp))
            {
                string lbl = resp.Payload.TryGetProperty("result", out var r) && r.TryGetProperty("account_label", out var a)
                    ? a.GetString() ?? "Connected"
                    : "Connected";
                return (true, $"Healthy ({lbl})");
            }
            return (false, ExtractError(resp));
        }

        public async Task<ConnectorSummaryDto?> DisconnectConnectorAsync(string connectorId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("connector.disconnect", new { connector_id = connectorId }, cancellationToken);
            return DeserializeNested<ConnectorSummaryDto>(resp, "connector");
        }

        public async Task<List<SkillRecordDto>> ListSkillsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("skill.list", new { }, cancellationToken);
            return DeserializeNested<List<SkillRecordDto>>(resp, "skills") ?? new List<SkillRecordDto>();
        }

        public async Task<bool> SetSkillEnabledAsync(string skillId, bool enabled, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("skill.set_enabled", new { skill_id = skillId, enabled }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<SkillRecordDto?> InstallSkillAsync(string skillId, string name, string description, string instructions, List<string> triggers, List<string> permissions, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("skill.install", new
            {
                skill_id = skillId,
                name,
                description,
                instructions,
                triggers,
                permissions
            }, cancellationToken);
            return DeserializeNested<SkillRecordDto>(resp, "skill");
        }

        public async Task<bool> DeleteSkillAsync(string skillId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("skill.delete", new { skill_id = skillId }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<bool> EditMemoryFactAsync(long id, string fact, string? category = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("memory.edit", new { id, fact, category }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<int> ClearMemoryCategoryAsync(string category, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("memory.clear_category", new { category }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("deleted_count", out var c))
            {
                return c.GetInt32();
            }
            return 0;
        }

        public async Task<bool> SetMemoryEnabledAsync(bool enabled, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("memory.set_enabled", new { enabled }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<ConnectorSummaryDto?> SetConnectorPermissionPolicyAsync(string connectorId, string permissionTier, List<string> allowedOperations, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("connector.set_permission_policy", new { connector_id = connectorId, permission_tier = permissionTier, allowed_operations = allowedOperations }, cancellationToken);
            return DeserializeNested<ConnectorSummaryDto>(resp, "connector");
        }

        public async Task<bool> PinMemoryFactAsync(long id, bool pinned, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("memory.pin", new { id, pinned }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<bool> ExcludeMemoryFactAsync(long id, bool excluded, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("memory.exclude", new { id, excluded }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<List<ProjectDto>> ListProjectsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.list", new { }, cancellationToken);
            return DeserializeNested<List<ProjectDto>>(resp, "projects") ?? new();
        }

        public async Task<ProjectDto?> CreateProjectAsync(string name, string description, string? workspacePath = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.create", new { name, description, workspace_path = workspacePath }, cancellationToken);
            return DeserializeNested<ProjectDto>(resp, "project");
        }

        public async Task<ProjectDetailDto?> GetProjectDetailAsync(string projectId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.get_detail", new { project_id = projectId }, cancellationToken);
            return DeserializeNested<ProjectDetailDto>(resp, "detail");
        }

        public async Task<bool> SetProjectLifecycleAsync(string projectId, string action, string? summary = null, CancellationToken cancellationToken = default)
        {
            var rpc = action.ToLowerInvariant() switch
            {
                "pause" => "project.pause",
                "resume" => "project.resume",
                "archive" => "project.archive",
                "complete" => "project.complete",
                _ => "project.update_status"
            };
            var resp = await SendRequestAsync(rpc, new { project_id = projectId, status = action, summary }, cancellationToken);
            return IsSuccessStatus(resp) && (!resp!.Payload.TryGetProperty("updated", out var u) || u.GetBoolean());
        }

        public async Task<ProjectDto?> UpdateProjectAutonomyAsync(string projectId, int autonomyLevel, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.update", new { project_id = projectId, autonomy_level = autonomyLevel, initiated_by_agent = false }, cancellationToken);
            return DeserializeNested<ProjectDto>(resp, "project");
        }

        public async Task<ProjectPlanDraftDto?> PlanProjectAsync(string projectId, bool persist = true, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.plan", new { project_id = projectId, persist }, cancellationToken);
            return DeserializeNested<ProjectPlanDraftDto>(resp, "plan");
        }

        public async Task<ProjectArtifactDto?> AttachProjectArtifactAsync(string projectId, string path, string kind = "file", CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.attach_artifact", new { project_id = projectId, path, kind }, cancellationToken);
            return DeserializeNested<ProjectArtifactDto>(resp, "artifact");
        }

        public async Task<ProjectDecisionDto?> AddProjectDecisionAsync(string projectId, string title, string rationale, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.add_decision", new { project_id = projectId, title, rationale, decided_by = "user" }, cancellationToken);
            return DeserializeNested<ProjectDecisionDto>(resp, "decision");
        }

        public async Task<bool> ReconcileProjectAsync(string projectId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.reconcile", new { project_id = projectId }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<ProactiveDigestDto?> GetProactiveDigestAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("coworker.proactive_digest", new { }, cancellationToken);
            return DeserializeNested<ProactiveDigestDto>(resp, "digest");
        }

        public async Task<string?> ExecuteProjectTaskAsync(string projectId, string taskId, bool hasExplicitApproval = false, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.execute_task", new { project_id = projectId, task_id = taskId, has_explicit_approval = hasExplicitApproval }, cancellationToken);
            if (resp == null) return "IPC unavailable";
            if (!string.IsNullOrEmpty(resp.Error)) return resp.Error;
            return resp.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var st) ? st.GetString() : "SUCCESS";
        }

        public async Task<bool> ApproveProjectTaskAsync(string projectId, string taskId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.approve_task", new { project_id = projectId, task_id = taskId }, cancellationToken);
            return resp != null && string.IsNullOrEmpty(resp.Error) && resp.Payload.ValueKind == JsonValueKind.Object
                && resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "APPROVED";
        }

        public async Task<bool> RejectProjectTaskAsync(string projectId, string taskId, string? reason = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.reject_task", new { project_id = projectId, task_id = taskId, reason }, cancellationToken);
            return resp != null && string.IsNullOrEmpty(resp.Error) && resp.Payload.ValueKind == JsonValueKind.Object
                && resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "REJECTED";
        }

        public async Task<string?> RetryProjectTaskAsync(string projectId, string taskId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.retry_task", new { project_id = projectId, task_id = taskId }, cancellationToken);
            if (resp == null) return "IPC unavailable";
            if (!string.IsNullOrEmpty(resp.Error)) return resp.Error;
            if (resp.Payload.ValueKind == JsonValueKind.Object)
            {
                string status = resp.Payload.TryGetProperty("status", out var st) ? (st.GetString() ?? "UNKNOWN") : "UNKNOWN";
                if (resp.Payload.TryGetProperty("reason", out var rs) && !string.IsNullOrWhiteSpace(rs.GetString()))
                {
                    return $"{status}: {rs.GetString()}";
                }
                return status;
            }
            return "UNKNOWN";
        }

        public async Task<bool> VerifyProjectTaskAsync(string projectId, string taskId, string? artifactPath = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.verify_task", new { project_id = projectId, task_id = taskId, artifact_path = artifactPath }, cancellationToken);
            return resp != null
                && string.IsNullOrEmpty(resp.Error)
                && resp.Payload.ValueKind == JsonValueKind.Object
                && resp.Payload.TryGetProperty("status", out var st)
                && st.GetString() == "VERIFIED";
        }

        public async Task<bool> CancelProjectTaskAsync(string projectId, string taskId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.cancel_task", new { project_id = projectId, task_id = taskId }, cancellationToken);
            return IsSuccessStatus(resp) && (!resp!.Payload.TryGetProperty("cancelled", out var c) || c.GetBoolean());
        }

        public async Task<bool> AddProjectMemoryAsync(string projectId, string fact, string memoryScope = "project_knowledge", bool pinned = false, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.add_memory", new { project_id = projectId, fact, memory_scope = memoryScope, pinned }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        public async Task<bool> DeleteProjectMemoryAsync(string projectId, long memoryId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("project.delete_memory", new { project_id = projectId, id = memoryId }, cancellationToken);
            return IsSuccessStatus(resp) && (!resp!.Payload.TryGetProperty("deleted", out var d) || d.GetBoolean());
        }

        public async Task<ProactiveSettingsDto?> GetProactiveSettingsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("coworker.get_proactive_settings", new { }, cancellationToken);
            return DeserializeNested<ProactiveSettingsDto>(resp, "settings");
        }

        public async Task<bool> UpdateProactiveSettingsAsync(ProactiveSettingsDto settings, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("coworker.update_proactive_settings", new { settings }, cancellationToken);
            return resp != null && string.IsNullOrEmpty(resp.Error);
        }

        public async Task<List<GoalDto>> ListGoalsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("goal.list", new { }, cancellationToken);
            return DeserializeNested<List<GoalDto>>(resp, "goals") ?? new();
        }

        public async Task<GoalDto?> CreateGoalAsync(string title, string description, string? projectId = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("goal.create", new { title, description, project_id = projectId }, cancellationToken);
            return DeserializeNested<GoalDto>(resp, "goal");
        }

        public async Task<MilestoneDto?> AddMilestoneAsync(string goalId, string title, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("goal.add_milestone", new { goal_id = goalId, title }, cancellationToken);
            return DeserializeNested<MilestoneDto>(resp, "milestone");
        }

        public async Task<GoalDto?> CompleteMilestoneAsync(string milestoneId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("goal.complete_milestone", new { milestone_id = milestoneId }, cancellationToken);
            return DeserializeNested<GoalDto>(resp, "goal");
        }

        public async Task<GoalExecutionBlueprintDto?> ConvertGoalToPlanAsync(string goalId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("goal.to_plan", new { goal_id = goalId }, cancellationToken);
            return DeserializeNested<GoalExecutionBlueprintDto>(resp, "plan");
        }

        public async Task<MonitoringSummaryDto?> GetMonitoringSummaryAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("monitoring.summary", new { }, cancellationToken);
            return DeserializePayload<MonitoringSummaryDto>(resp);
        }

        public async Task<ArtifactVerificationDto?> VerifyArtifactAsync(string path, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("research.verify_artifact", new { path }, cancellationToken);
            return DeserializeNested<ArtifactVerificationDto>(resp, "artifact");
        }

        public async Task<List<ConversationRecordDto>> ListConversationsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("conversation.list", new { }, cancellationToken);
            return DeserializeNested<List<ConversationRecordDto>>(resp, "conversations") ?? new();
        }

        public async Task<ConversationRecordDto?> CreateConversationAsync(string? title = null, string? projectId = null, string? goalId = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("conversation.create", new { title, project_id = projectId, goal_id = goalId }, cancellationToken);
            return DeserializeNested<ConversationRecordDto>(resp, "conversation");
        }

        public async Task<List<ConversationMessageRecordDto>> GetConversationMessagesAsync(string conversationId, int limit = 100, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("conversation.messages", new { conversation_id = conversationId, limit }, cancellationToken);
            return DeserializeNested<List<ConversationMessageRecordDto>>(resp, "messages") ?? new();
        }

        public async Task<bool> RenameConversationAsync(string conversationId, string title, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("conversation.rename", new { conversation_id = conversationId, title }, cancellationToken);
            return IsSuccessStatus(resp) && (!resp!.Payload.TryGetProperty("updated", out var u) || u.GetBoolean());
        }

        public async Task<bool> ArchiveConversationAsync(string conversationId, bool archived = true, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("conversation.archive", new { conversation_id = conversationId, archived }, cancellationToken);
            return IsSuccessStatus(resp) && (!resp!.Payload.TryGetProperty("updated", out var u) || u.GetBoolean());
        }

        public async Task<bool> DeleteConversationAsync(string conversationId, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("conversation.delete", new { conversation_id = conversationId }, cancellationToken);
            return IsSuccessStatus(resp) && (!resp!.Payload.TryGetProperty("deleted", out var d) || d.GetBoolean());
        }

        public async Task<bool> SetRuntimePostureAsync(string posture, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("runtime.set_posture", new { posture }, cancellationToken);
            return IsSuccessStatus(resp);
        }

        // SON V7.0 Live Computer Intelligence IPC Operations
        public async Task<LiveSessionSnapshotDto?> GetLiveStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.status", new { }, cancellationToken);
            return DeserializeNested<LiveSessionSnapshotDto>(resp, "snapshot");
        }

        public async Task<List<MonitorDescriptorDto>> ListLiveMonitorsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.list_monitors", new { }, cancellationToken);
            return DeserializeNested<List<MonitorDescriptorDto>>(resp, "monitors") ?? new List<MonitorDescriptorDto>();
        }

        public async Task<List<LiveSessionSummaryDto>> ListLiveSessionsAsync(int limit = 20, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.sessions", new { limit }, cancellationToken);
            return DeserializeNested<List<LiveSessionSummaryDto>>(resp, "sessions") ?? new List<LiveSessionSummaryDto>();
        }

        public async Task<LiveSessionSnapshotDto?> StartLiveSessionAsync(LiveCaptureSettingsDto? captureSettings = null, LiveAudioSettingsDto? audioSettings = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.start", new { capture_settings = captureSettings, audio_settings = audioSettings }, cancellationToken);
            return DeserializeNested<LiveSessionSnapshotDto>(resp, "snapshot");
        }

        public async Task<LiveSessionSnapshotDto?> PauseLiveSessionAsync(string? reason = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.pause", new { reason }, cancellationToken);
            return DeserializeNested<LiveSessionSnapshotDto>(resp, "snapshot");
        }

        public async Task<LiveSessionSnapshotDto?> ResumeLiveSessionAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.resume", new { }, cancellationToken);
            return DeserializeNested<LiveSessionSnapshotDto>(resp, "snapshot");
        }

        public async Task<LiveSessionSnapshotDto?> TakeLiveControlAsync(string? reason = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.take_control", new { reason }, cancellationToken);
            return DeserializeNested<LiveSessionSnapshotDto>(resp, "snapshot");
        }

        public async Task<LiveSessionSnapshotDto?> StopLiveSessionAsync(string? reason = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.stop", new { reason }, cancellationToken);
            return DeserializeNested<LiveSessionSnapshotDto>(resp, "snapshot");
        }

        public async Task<LiveKillResultDto?> TriggerLiveKillSwitchAsync(string? reason = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.kill_switch", new { reason }, cancellationToken);
            return DeserializePayload<LiveKillResultDto>(resp);
        }

        public async Task<LiveSessionSnapshotDto?> RecoverLiveSessionAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.recover", new { }, cancellationToken);
            return DeserializeNested<LiveSessionSnapshotDto>(resp, "snapshot");
        }

        public async Task<LiveSessionSnapshotDto?> UpdateLiveSettingsAsync(LiveCaptureSettingsDto? captureSettings, LiveAudioSettingsDto? audioSettings, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.update_settings", new { capture_settings = captureSettings, audio_settings = audioSettings }, cancellationToken);
            return DeserializeNested<LiveSessionSnapshotDto>(resp, "snapshot");
        }

        public async Task<LivePreviewFrameDto?> GetLivePreviewAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.preview", new { }, cancellationToken);
            return DeserializeNested<LivePreviewFrameDto>(resp, "frame");
        }

        public async Task<DesktopObservationDto?> ObserveLiveOnceAsync(bool capturePixels = true, bool useVisionModel = false, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.observe_once", new { capture_pixels = capturePixels, use_vision_model = useVisionModel, allow_when_idle = true }, cancellationToken);
            return DeserializeNested<DesktopObservationDto>(resp, "observation");
        }

        public async Task<PartialPreparationDto?> SendLivePartialTranscriptAsync(string text, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.partial_transcript", new { text }, cancellationToken);
            return DeserializeNested<PartialPreparationDto>(resp, "partial");
        }

        public async Task<LiveTaskResultDto?> SendLiveVoiceCommandAsync(string text, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.voice_command", new { text }, cancellationToken);
            return DeserializePayload<LiveTaskResultDto>(resp);
        }

        public async Task<LiveTaskResultDto?> SubmitLiveTaskAsync(string goal, string? conversationId = null, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.submit_task", new { goal, conversation_id = conversationId }, cancellationToken);
            return DeserializePayload<LiveTaskResultDto>(resp);
        }

        // SON V8.2 Project Skydive Multimodal Session IPC Operations
        public async Task<MultimodalStatusDto?> GetMultimodalStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.multimodal_status", new { }, cancellationToken);
            return DeserializeNested<MultimodalStatusDto>(resp, "multimodal");
        }

        public async Task<MultimodalStatusDto?> SetLiveMicMutedAsync(bool muted, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.set_mic_muted", new { muted }, cancellationToken);
            return DeserializeNested<MultimodalStatusDto>(resp, "multimodal");
        }

        public async Task<MultimodalStatusDto?> StopLiveGenerationAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("live.stop_generation", new { }, cancellationToken);
            return DeserializeNested<MultimodalStatusDto>(resp, "multimodal");
        }

        public async Task<MultimodalAskResultDto?> AskMultimodalAsync(
            string question,
            bool speak = false,
            bool forceVision = false,
            string source = "text",
            string mode = "auto",
            CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync(
                "live.multimodal_ask",
                new { question, speak, force_vision = forceVision, source, mode, refresh_observation = true },
                cancellationToken);
            return DeserializePayload<MultimodalAskResultDto>(resp);
        }

        // SON V8.3 Live Workflow Plan, Approval & Verified Artifact IPC Operations
        public async Task<LivePlanWorkflowResultDto?> PlanLiveWorkflowAsync(
            string goal,
            string workflowKind,
            string? outputFolder,
            string? filename = null,
            string? documentPath = null,
            bool forceVision = false,
            string source = "text",
            bool useLlm = true,
            string? browserSessionId = null,
            bool requireBrowserCdp = false,
            CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync(
                "live.plan_workflow",
                new
                {
                    goal,
                    workflow_kind = workflowKind,
                    output_folder = outputFolder,
                    filename,
                    document_path = documentPath,
                    force_vision = forceVision,
                    source,
                    use_llm = useLlm,
                    browser_session_id = browserSessionId,
                    require_browser_cdp = requireBrowserCdp
                },
                cancellationToken);
            return DeserializePayload<LivePlanWorkflowResultDto>(resp);
        }

        // SON V8.3.1 Policy-Gated Browser Navigation IPC Operations
        public async Task<BrowserSessionInfoDto?> CreateBrowserSessionWithPolicyAsync(
            bool headless = true,
            List<string>? allowedLocalOrigins = null,
            List<string>? allowedDomains = null,
            CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync(
                "browser.create_session",
                new
                {
                    headless,
                    allowed_local_origins = allowedLocalOrigins ?? new List<string>(),
                    allowed_domains = allowedDomains ?? new List<string>()
                },
                cancellationToken);
            return DeserializeNested<BrowserSessionInfoDto>(resp, "session");
        }

        public async Task<BrowserNavigateResultDto?> NavigateBrowserAsync(
            string sessionId,
            string url,
            string? tabId = null,
            double timeoutSecs = 15.0,
            CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync(
                "browser.navigate",
                new
                {
                    session_id = sessionId,
                    url,
                    tab_id = tabId,
                    timeout_secs = timeoutSecs
                },
                cancellationToken);
            return DeserializePayload<BrowserNavigateResultDto>(resp);
        }

        // SON V8.4 Multi-Application Computer Use IPC Operations
        public async Task<MultiAppStatusDto?> GetMultiAppStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("computer.multi_app_status", new { }, cancellationToken);
            return DeserializePayload<MultiAppStatusDto>(resp);
        }

        public async Task<MultiAppActionResultDto?> PlanMultiAppAsync(
            string goal,
            string workflowKind,
            string? outputFolder,
            string? filename = null,
            string? documentPath = null,
            string? browserSessionId = null,
            bool useLlm = true,
            CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync(
                "computer.plan_multi_app",
                new
                {
                    goal,
                    workflow_kind = workflowKind,
                    output_folder = outputFolder,
                    filename,
                    document_path = documentPath,
                    browser_session_id = browserSessionId,
                    use_llm = useLlm
                },
                cancellationToken);
            return DeserializePayload<MultiAppActionResultDto>(resp);
        }

        public async Task<MultiAppActionResultDto?> ResolveMultiAppApprovalAsync(
            bool approved,
            bool openNotepad = false,
            CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync(
                "computer.resolve_multi_app_approval",
                new { approved, open_notepad = openNotepad },
                cancellationToken);
            return DeserializePayload<MultiAppActionResultDto>(resp);
        }

        public async Task<MultiAppActionResultDto?> CancelMultiAppAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("computer.cancel_multi_app", new { }, cancellationToken);
            return DeserializePayload<MultiAppActionResultDto>(resp);
        }

        public async Task<MultiAppActionResultDto?> RecoverMultiAppAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("computer.recover_multi_app", new { }, cancellationToken);
            return DeserializePayload<MultiAppActionResultDto>(resp);
        }

        public async Task<LiveResolveApprovalResultDto?> ResolveLiveWorkflowApprovalAsync(
            string? planId,
            string? approvalId,
            bool approved,
            CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync(
                "live.resolve_workflow_approval",
                new
                {
                    plan_id = planId,
                    approval_id = approvalId,
                    approved
                },
                cancellationToken);
            return DeserializePayload<LiveResolveApprovalResultDto>(resp);
        }

        private static T? DeserializePayload<T>(IpcResponseEnvelope? resp)
        {
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<T>(JsonOptions); } catch { }
            }
            return default;
        }

        private static T? DeserializeNested<T>(IpcResponseEnvelope? resp, string propertyName)
        {
            if (resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty(propertyName, out var el))
            {
                try { return el.Deserialize<T>(JsonOptions); } catch { }
            }
            return default;
        }

        private static bool IsSuccessStatus(IpcResponseEnvelope? resp) =>
            resp?.Payload.ValueKind == JsonValueKind.Object &&
            resp.Payload.TryGetProperty("status", out var st) &&
            st.GetString() == "SUCCESS";

        private static string ExtractError(IpcResponseEnvelope? resp)
        {
            if (resp == null) return "Backend IPC unavailable.";
            if (!string.IsNullOrWhiteSpace(resp.Error)) return resp.Error;
            if (resp.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("message", out var m))
                return m.GetString() ?? "Operation failed.";
            return "Operation failed.";
        }

        /// <summary>Disposes all pooled pipe slots and the pool semaphore.</summary>
        public void Dispose()
        {
            if (_disposed) return;
            _disposed = true;
            for (int i = 0; i < PoolSize; i++)
            {
                _slots[i]?.Dispose();
            }
            _poolGate.Dispose();
        }
    }
}

