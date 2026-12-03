// SON.Desktop/Services/NamedPipeIpcClient.cs — High-Performance Named Pipe Client with Length Prefix Framing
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
    public class NamedPipeIpcClient : IIpcClient
    {
        private readonly string _pipeName;
        private const int MaxMessageSize = 10 * 1024 * 1024; // 10MB safety cap
        private const int PoolSize = 4;
        private static readonly JsonSerializerOptions JsonOptions = new()
        {
            PropertyNameCaseInsensitive = true,
        };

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

        private void NotifyConnectionState(bool isConnected)
        {
            if (_wasConnected != isConnected)
            {
                _wasConnected = isConnected;
                ConnectionChanged?.Invoke(this, isConnected);
            }
        }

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

        public async Task<bool> ConnectAsync(CancellationToken cancellationToken = default)
        {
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

        private async Task<PipeSlot?> AcquireSlotAsync(bool preferPrimary, CancellationToken cancellationToken)
        {
            if (preferPrimary)
            {
                await _poolGate.WaitAsync(cancellationToken);
                await _slots[0].IoLock.WaitAsync(cancellationToken);
                return _slots[0];
            }

            await _poolGate.WaitAsync(cancellationToken);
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

        private void ReleaseSlot(PipeSlot slot)
        {
            slot.IoLock.Release();
            _poolGate.Release();
        }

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

        private async Task<IpcResponseEnvelope?> SendRequestAsync(string action, object? payload, CancellationToken cancellationToken = default)
        {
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
                    ActiveModel = result.ActiveModel;
                }
                return result;
            }
            return null;
        }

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
            var resp = await SendRequestAsync("voice_listen", new { max_secs = maxSeconds, auto_chat = true, speak_response = true }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                bool ok = resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS";
                string transcript = resp.Payload.TryGetProperty("transcript", out var tr) ? (tr.GetString() ?? string.Empty) : string.Empty;
                string reply = string.Empty;
                if (resp.Payload.TryGetProperty("chat", out var ch) && ch.ValueKind == JsonValueKind.Object && ch.TryGetProperty("response_text", out var rt))
                {
                    reply = rt.GetString() ?? string.Empty;
                }
                return (ok, transcript, reply);
            }
            return (false, string.Empty, resp?.Error ?? "Voice request failed.");
        }

        public async Task<bool> VoiceStopAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("voice_stop", new { }, cancellationToken);
            return resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS";
        }

        public async Task<bool> SetActiveModelAsync(string modelName, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("model_set", new { model = modelName }, cancellationToken);
            return resp?.Payload.ValueKind == JsonValueKind.Object && resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS";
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

        public async Task<WorkflowListResultDto?> ListWorkflowsAsync(string? stateFilter = null, int limit = 50, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("workflow.list", new { schema_version = "1.0", state = stateFilter, limit }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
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

        public async Task<ComputerUseStatusDto?> GetComputerUseStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("computer.get_status", new { schema_version = "1.0", actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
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

        public async Task<AutomationStatusResponseDto?> GetAutomationCenterStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("automation.get_status", new { schema_version = "1.0", actor = ActiveUserId ?? "usr_primary" }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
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

        public async Task<RuntimeStatusDto?> GetRuntimeStatusAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("runtime.get_status", new { }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<RuntimeStatusDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<RuntimeStatusDto?> SetRuntimeModeAsync(string mode, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("runtime.set_mode", new { mode }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<RuntimeStatusDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<SystemHealthResponseDto?> GetSystemHealthAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("system.health", new { }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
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

        public async Task<ModelListResultDto?> ListModelsAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("model_list", new { }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try
                {
                    var res = resp.Payload.Deserialize<ModelListResultDto>(JsonOptions);
                    if (res != null && !string.IsNullOrWhiteSpace(res.ActiveModel))
                    {
                        ActiveModel = res.ActiveModel;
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
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<VoiceDevicesResultDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<SttCapabilitiesResultDto?> GetSttCapabilitiesAsync(CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("stt_capabilities", new { }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                try { return resp.Payload.Deserialize<SttCapabilitiesResultDto>(JsonOptions); } catch { }
            }
            return null;
        }

        public async Task<(bool Success, string Backend, bool Interrupted)> VoiceSpeakAsync(string text, CancellationToken cancellationToken = default)
        {
            var resp = await SendRequestAsync("voice_speak", new { text }, cancellationToken);
            if (resp?.Payload.ValueKind == JsonValueKind.Object)
            {
                bool ok = resp.Payload.TryGetProperty("status", out var st) && st.GetString() == "SUCCESS";
                string backend = resp.Payload.TryGetProperty("backend", out var b) ? (b.GetString() ?? "local") : "local";
                bool interrupted = resp.Payload.TryGetProperty("interrupted", out var intr) && intr.GetBoolean();
                return (ok, backend, interrupted);
            }
            return (false, resp?.Error ?? "unavailable", false);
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

