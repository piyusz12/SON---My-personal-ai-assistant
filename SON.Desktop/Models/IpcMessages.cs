// SON.Desktop/Models/IpcMessages.cs — Strongly-typed IPC DTOs matching IPC_PROTOCOL.md
//
// Architectural role in SON.Desktop:
//   - Defines the wire request/response envelopes (`IpcMessageEnvelope`, `IpcResponseEnvelope`) and core
//     payload/result DTOs shared across NamedPipeIpcClient and all ViewModels (handshake, chat, hardware telemetry,
//     security/approvals, memory facts, runtime resource governor, model list, and voice/STT capabilities).
using System;
using System.Collections.Generic;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace SON.Desktop.Models
{
    /// <summary>Standard IPC request envelope serialized inside each length-prefixed Named Pipe frame.</summary>
    public class IpcMessageEnvelope
    {
        [JsonPropertyName("protocol_version")]
        public string ProtocolVersion { get; set; } = "1.0";

        [JsonPropertyName("message_id")]
        public string MessageId { get; set; } = $"msg_{Guid.NewGuid():N}";

        [JsonPropertyName("request_id")]
        public string RequestId { get; set; } = $"req_{Guid.NewGuid():N}";

        [JsonPropertyName("message_type")]
        public string MessageType { get; set; } = "REQUEST";

        [JsonPropertyName("action")]
        public string Action { get; set; } = string.Empty;

        [JsonPropertyName("timestamp")]
        public double Timestamp { get; set; } = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() / 1000.0;

        [JsonPropertyName("payload")]
        public object? Payload { get; set; }

        [JsonPropertyName("error")]
        public string? Error { get; set; }

        [JsonPropertyName("message")]
        public string? Message { get; set; }
    }

    /// <summary>Standard IPC response envelope with a deferred <see cref="JsonElement"/> payload.</summary>
    public class IpcResponseEnvelope
    {
        [JsonPropertyName("protocol_version")]
        public string ProtocolVersion { get; set; } = "1.0";

        [JsonPropertyName("message_id")]
        public string MessageId { get; set; } = string.Empty;

        [JsonPropertyName("request_id")]
        public string RequestId { get; set; } = string.Empty;

        [JsonPropertyName("message_type")]
        public string MessageType { get; set; } = string.Empty;

        [JsonPropertyName("action")]
        public string Action { get; set; } = string.Empty;

        [JsonPropertyName("timestamp")]
        public double Timestamp { get; set; }

        [JsonPropertyName("payload")]
        public JsonElement Payload { get; set; }

        [JsonPropertyName("error")]
        public string? Error { get; set; }

        [JsonPropertyName("message")]
        public string? Message { get; set; }
    }

    /// <summary>Authentication and client capability handshake request payload.</summary>
    public class HandshakePayload
    {
        [JsonPropertyName("client_version")]
        public string ClientVersion { get; set; } = "1.0.0";

        [JsonPropertyName("client_type")]
        public string ClientType { get; set; } = "wpf_desktop";

        [JsonPropertyName("requested_user_id")]
        public string RequestedUserId { get; set; } = "usr_primary";

        [JsonPropertyName("auth_token")]
        public string? AuthToken { get; set; }
    }

    /// <summary>Session metadata and active model returned after a successful backend handshake.</summary>
    public class HandshakeResult
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("user_id")]
        public string? UserId { get; set; } = string.Empty;

        [JsonPropertyName("session_id")]
        public string? SessionId { get; set; } = string.Empty;

        [JsonPropertyName("server_version")]
        public string ServerVersion { get; set; } = string.Empty;

        [JsonPropertyName("active_model")]
        public string ActiveModel { get; set; } = string.Empty;

        [JsonPropertyName("active_profile_id")]
        public string ActiveProfileId { get; set; } = "prof_default";

        [JsonPropertyName("assistant_name")]
        public string AssistantName { get; set; } = "SON";

        [JsonPropertyName("owner_display_name")]
        public string OwnerDisplayName { get; set; } = "Owner";

        [JsonPropertyName("operating_mode")]
        public string OperatingMode { get; set; } = "local_only";

        [JsonPropertyName("default_agent_mode")]
        public string DefaultAgentMode { get; set; } = "ask";

        [JsonPropertyName("onboarding_completed")]
        public bool OnboardingCompleted { get; set; }

        [JsonPropertyName("error")]
        public string? Error { get; set; }

        [JsonPropertyName("features_enabled")]
        public List<string> FeaturesEnabled { get; set; } = new();
    }

    /// <summary>Chat prompt submission payload bound to user, session, and conversation IDs.</summary>
    public class ChatSendPayload
    {
        [JsonPropertyName("prompt")]
        public string Prompt { get; set; } = string.Empty;

        [JsonPropertyName("user_id")]
        public string UserId { get; set; } = "usr_primary";

        [JsonPropertyName("session_id")]
        public string? SessionId { get; set; }

        [JsonPropertyName("conversation_id")]
        public string ConversationId { get; set; } = "conv_desktop";

        [JsonPropertyName("agent_mode")]
        public string? AgentMode { get; set; }

        [JsonPropertyName("operating_mode")]
        public string? OperatingMode { get; set; }

        [JsonPropertyName("provider_id")]
        public string? ProviderId { get; set; }

        [JsonPropertyName("model")]
        public string? Model { get; set; }

        [JsonPropertyName("cloud_confirmed")]
        public bool? CloudConfirmed { get; set; }
    }

    /// <summary>Trace of a single tool invocation executed during an assistant turn.</summary>
    public class ToolResultItem
    {
        [JsonPropertyName("tool_name")]
        public string ToolName { get; set; } = string.Empty;

        [JsonPropertyName("success")]
        public bool Success { get; set; }

        [JsonPropertyName("output")]
        public string Output { get; set; } = string.Empty;

        [JsonPropertyName("error")]
        public string? Error { get; set; }

        [JsonPropertyName("message")]
        public string? Message { get; set; }

        [JsonPropertyName("risk_tier")]
        public string RiskTier { get; set; } = "low";

        [JsonPropertyName("requires_approval")]
        public bool RequiresApproval { get; set; }
    }

    /// <summary>Response returned by <c>chat_send</c> including text, latency, tool traces, and approval gates.</summary>
    public class ChatResult
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("response")]
        public string Response { get; set; } = string.Empty;

        [JsonPropertyName("error")]
        public string? Error { get; set; }

        [JsonPropertyName("message")]
        public string? Message { get; set; }

        [JsonPropertyName("duration_ms")]
        public double DurationMs { get; set; }

        [JsonPropertyName("session_id")]
        public string? SessionId { get; set; }

        [JsonPropertyName("tool_results")]
        public List<ToolResultItem> ToolResults { get; set; } = new();

        [JsonPropertyName("pending_approval")]
        public JsonElement? PendingApproval { get; set; }

        [JsonPropertyName("execution_metadata")]
        public Dictionary<string, JsonElement>? ExecutionMetadata { get; set; }
    }

    /// <summary>Incremental streaming event received from <c>chat_stream_next</c> (`SON V5.1`).</summary>
    public class ChatStreamWireEventDto
    {
        [JsonPropertyName("kind")]
        public string Kind { get; set; } = string.Empty;

        [JsonPropertyName("label")]
        public string? Label { get; set; }

        [JsonPropertyName("text")]
        public string? Text { get; set; }

        [JsonPropertyName("name")]
        public string? Name { get; set; }

        [JsonPropertyName("tool_name")]
        public string? ToolName { get; set; }

        [JsonPropertyName("success")]
        public bool? Success { get; set; }

        [JsonPropertyName("preview")]
        public string? Preview { get; set; }

        [JsonPropertyName("message")]
        public string? Message { get; set; }

        [JsonPropertyName("provider_id")]
        public string? ProviderId { get; set; }

        [JsonPropertyName("model")]
        public string? Model { get; set; }

        [JsonPropertyName("is_local")]
        public bool? IsLocal { get; set; }

        [JsonPropertyName("assistant_name")]
        public string? AssistantName { get; set; }

        [JsonPropertyName("operating_mode")]
        public string? OperatingMode { get; set; }

        [JsonPropertyName("estimated_cost_usd")]
        public double? EstimatedCostUsd { get; set; }

        [JsonPropertyName("duration_ms")]
        public double? DurationMs { get; set; }

        [JsonPropertyName("status")]
        public string? Status { get; set; }
    }

    /// <summary>Long-poll batch envelope returned by <c>chat_stream_next</c>.</summary>
    public class ChatStreamNextDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("done")]
        public bool Done { get; set; }

        [JsonPropertyName("stream_id")]
        public string StreamId { get; set; } = string.Empty;

        [JsonPropertyName("events")]
        public List<ChatStreamWireEventDto> Events { get; set; } = new();

        [JsonPropertyName("final_response")]
        public ChatResult? FinalResponse { get; set; }
    }

    /// <summary>Live CPU, RAM, GPU/VRAM, Ollama, and adaptive polling metrics from <c>hardware_telemetry</c>.</summary>
    public class HardwareTelemetryResult
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("cpu_percent")]
        public double CpuPercent { get; set; }

        [JsonPropertyName("ram_used_bytes")]
        public long RamUsedBytes { get; set; }

        [JsonPropertyName("ram_total_bytes")]
        public long RamTotalBytes { get; set; }

        [JsonPropertyName("gpu_percent")]
        public double GpuPercent { get; set; }

        [JsonPropertyName("vram_used_bytes")]
        public long VramUsedBytes { get; set; }

        [JsonPropertyName("vram_total_bytes")]
        public long VramTotalBytes { get; set; }

        [JsonPropertyName("ollama_active")]
        public bool OllamaActive { get; set; }

        [JsonPropertyName("model_name")]
        public string ModelName { get; set; } = string.Empty;

        [JsonPropertyName("configured_mode")]
        public string ConfiguredMode { get; set; } = "auto";

        [JsonPropertyName("effective_mode")]
        public string EffectiveMode { get; set; } = "balanced";

        [JsonPropertyName("pressure_state")]
        public string PressureState { get; set; } = "normal";

        [JsonPropertyName("telemetry_interval_ms")]
        public int TelemetryIntervalMs { get; set; } = 4000;

        [JsonPropertyName("background_polling_interval_ms")]
        public int BackgroundPollingIntervalMs { get; set; } = 5000;

        public double RamUsedGb => RamUsedBytes / (1024.0 * 1024.0 * 1024.0);
        public double RamTotalGb => RamTotalBytes / (1024.0 * 1024.0 * 1024.0);
        public double VramUsedGb => VramUsedBytes / (1024.0 * 1024.0 * 1024.0);
        public double VramTotalGb => VramTotalBytes / (1024.0 * 1024.0 * 1024.0);
    }

    /// <summary>Pending human-in-the-loop tool approval request returned by <c>approvals_list</c>.</summary>
    public class ApprovalItem
    {
        [JsonPropertyName("approval_id")]
        public string ApprovalId { get; set; } = string.Empty;

        [JsonPropertyName("tool_name")]
        public string ToolName { get; set; } = string.Empty;

        [JsonPropertyName("risk_level")]
        public string RiskLevel { get; set; } = "MEDIUM";

        [JsonPropertyName("arguments")]
        public Dictionary<string, object> Arguments { get; set; } = new();

        [JsonPropertyName("status")]
        public string Status { get; set; } = "PENDING";

        [JsonPropertyName("created_at")]
        public double CreatedAt { get; set; }

        [JsonPropertyName("expires_at")]
        public double ExpiresAt { get; set; }

        [JsonPropertyName("user_id")]
        public string UserId { get; set; } = string.Empty;

        public string ArgumentsSummary
        {
            get
            {
                if (Arguments == null || Arguments.Count == 0) return "none";
                return JsonSerializer.Serialize(Arguments);
            }
        }
    }

    /// <summary>Security subsystem status and recent audit log entries from <c>security_status</c>.</summary>
    public class SecurityStatusResult
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("policy_engine")]
        public string PolicyEngine { get; set; } = string.Empty;

        [JsonPropertyName("approval_manager")]
        public string ApprovalManager { get; set; } = string.Empty;

        [JsonPropertyName("audit_logger")]
        public string AuditLogger { get; set; } = string.Empty;

        [JsonPropertyName("pending_approvals_count")]
        public int PendingApprovalsCount { get; set; }

        [JsonPropertyName("recent_events")]
        public List<Dictionary<string, object>> RecentEvents { get; set; } = new();
    }

    /// <summary>Persisted long-term memory fact returned by <c>memory_list</c>.</summary>
    public class MemoryFactItem
    {
        [JsonPropertyName("id")]
        public int Id { get; set; }

        [JsonPropertyName("fact")]
        public string Fact { get; set; } = string.Empty;

        [JsonPropertyName("category")]
        public string Category { get; set; } = "general";

        [JsonPropertyName("confidence")]
        public double Confidence { get; set; } = 1.0;

        [JsonPropertyName("pinned")]
        public bool Pinned { get; set; }

        [JsonPropertyName("excluded")]
        public bool Excluded { get; set; }

        [JsonPropertyName("decay_score")]
        public double DecayScore { get; set; } = 1.0;

        [JsonPropertyName("created_at")]
        public string CreatedAt { get; set; } = string.Empty;
    }

    /// <summary>Adaptive Resource Governor throttling limits and current hardware pressure state.</summary>
    public class RuntimeLimitsDto
    {
        [JsonPropertyName("configured_mode")]
        public string ConfiguredMode { get; set; } = "auto";

        [JsonPropertyName("effective_mode")]
        public string EffectiveMode { get; set; } = "balanced";

        [JsonPropertyName("pressure_state")]
        public string PressureState { get; set; } = "normal";

        [JsonPropertyName("cpu_percent")]
        public double CpuPercent { get; set; }

        [JsonPropertyName("ram_used_percent")]
        public double RamUsedPercent { get; set; }

        [JsonPropertyName("vram_used_percent")]
        public double VramUsedPercent { get; set; }

        [JsonPropertyName("on_ac_power")]
        public bool OnAcPower { get; set; } = true;

        [JsonPropertyName("max_concurrent_workflows")]
        public int MaxConcurrentWorkflows { get; set; } = 2;

        [JsonPropertyName("max_concurrent_inference")]
        public int MaxConcurrentInference { get; set; } = 1;

        [JsonPropertyName("telemetry_interval_ms")]
        public int TelemetryIntervalMs { get; set; } = 4000;

        [JsonPropertyName("background_polling_interval_ms")]
        public int BackgroundPollingIntervalMs { get; set; } = 5000;

        [JsonPropertyName("reason")]
        public string Reason { get; set; } = string.Empty;
    }

    /// <summary>Response wrapper for <c>runtime.get_status</c> and <c>runtime.set_mode</c>.</summary>
    public class RuntimeStatusDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("limits")]
        public RuntimeLimitsDto Limits { get; set; } = new();
    }

    /// <summary>Available local models and currently selected model from <c>model_list</c>.</summary>
    public class ModelListResultDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("active_model")]
        public string ActiveModel { get; set; } = string.Empty;

        [JsonPropertyName("models")]
        public List<string> Models { get; set; } = new();
    }

    /// <summary>Audio capture or playback device metadata from <c>voice_devices</c>.</summary>
    public class AudioDeviceDto
    {
        [JsonPropertyName("name")]
        public string Name { get; set; } = string.Empty;

        [JsonPropertyName("is_input")]
        public bool IsInput { get; set; }

        [JsonPropertyName("is_output")]
        public bool IsOutput { get; set; }

        [JsonPropertyName("is_default")]
        public bool IsDefault { get; set; }

        public string DisplayLabel => IsDefault ? $"{Name} (Default)" : Name;
    }

    /// <summary>Installed Windows OneCore/WinRT voice metadata.</summary>
    public class WinRtVoiceDto
    {
        [JsonPropertyName("id")]
        public string Id { get; set; } = string.Empty;

        [JsonPropertyName("name")]
        public string Name { get; set; } = string.Empty;

        [JsonPropertyName("language")]
        public string Language { get; set; } = string.Empty;
    }

    /// <summary>Result returned by voice capture + conversational reply turn.</summary>
    public class VoiceListenOutcomeDto
    {
        public bool Success { get; set; }
        public string Transcript { get; set; } = string.Empty;
        public string Response { get; set; } = string.Empty;
        public string Engine { get; set; } = string.Empty;
        public string SpokenBackend { get; set; } = string.Empty;
        public string? FallbackWarning { get; set; }
        public double DurationMs { get; set; }
    }

    /// <summary>Voice subsystem device inventory and Piper/WinRT TTS availability.</summary>
    public class VoiceDevicesResultDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("devices")]
        public List<AudioDeviceDto> Devices { get; set; } = new();

        [JsonPropertyName("winrt_voices")]
        public List<WinRtVoiceDto> WinRtVoices { get; set; } = new();

        [JsonPropertyName("state")]
        public string State { get; set; } = "Idle";

        [JsonPropertyName("piper_available")]
        public bool PiperAvailable { get; set; }
    }

    /// <summary>Offline Whisper speech-to-text binary and language model availability.</summary>
    public class SttCapabilityReportDto
    {
        [JsonPropertyName("whisper_binary_found")]
        public string? WhisperBinaryFound { get; set; }

        [JsonPropertyName("whisper_model_found")]
        public string? WhisperModelFound { get; set; }

        [JsonPropertyName("english_offline_available")]
        public bool EnglishOfflineAvailable { get; set; }

        [JsonPropertyName("hindi_hinglish_offline_available")]
        public bool HindiHinglishOfflineAvailable { get; set; }

        [JsonPropertyName("provisioning_guide")]
        public string? ProvisioningGuide { get; set; }

        [JsonPropertyName("faster_whisper_python")]
        public string? FasterWhisperPython { get; set; }

        [JsonPropertyName("faster_whisper_model")]
        public string? FasterWhisperModel { get; set; }

        [JsonPropertyName("faster_whisper_available_models")]
        public List<string> FasterWhisperAvailableModels { get; set; } = new();

        [JsonPropertyName("active_multilingual_backend")]
        public string? ActiveMultilingualBackend { get; set; }

        [JsonPropertyName("microphone_devices_count")]
        public int MicrophoneDevicesCount { get; set; }
    }

    /// <summary>Response wrapper for <c>stt_capabilities</c> including Windows SAPI voices.</summary>
    public class SttCapabilitiesResultDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("capabilities")]
        public SttCapabilityReportDto Capabilities { get; set; } = new();

        [JsonPropertyName("sapi_voices")]
        public List<string> SapiVoices { get; set; } = new();
    }

    // --- SON V4.7 Python Extensions Runtime DTOs ---

    /// <summary>Discovered Python interpreter availability and version metadata from <c>python.status</c>.</summary>
    public class PythonRuntimeInfoDto
    {
        [JsonPropertyName("available")]
        public bool Available { get; set; }

        [JsonPropertyName("source")]
        public string Source { get; set; } = "unavailable";

        [JsonPropertyName("executable_path")]
        public string? ExecutablePath { get; set; }

        [JsonPropertyName("version_string")]
        public string? VersionString { get; set; }

        [JsonPropertyName("uv_available")]
        public bool UvAvailable { get; set; }

        [JsonPropertyName("uv_version")]
        public string? UvVersion { get; set; }

        [JsonPropertyName("reason")]
        public string Reason { get; set; } = string.Empty;
    }

    /// <summary>Live status, dependencies, and resource telemetry for one isolated Python worker.</summary>
    public class PythonWorkerSummaryDto
    {
        [JsonPropertyName("worker_id")]
        public string WorkerId { get; set; } = string.Empty;

        [JsonPropertyName("display_name")]
        public string DisplayName { get; set; } = string.Empty;

        [JsonPropertyName("description")]
        public string Description { get; set; } = string.Empty;

        [JsonPropertyName("version")]
        public string Version { get; set; } = string.Empty;

        [JsonPropertyName("state")]
        public string State { get; set; } = "discovered";

        [JsonPropertyName("enabled")]
        public bool Enabled { get; set; } = true;

        [JsonPropertyName("operations")]
        public List<string> Operations { get; set; } = new();

        [JsonPropertyName("required_packages")]
        public List<string> RequiredPackages { get; set; } = new();

        [JsonPropertyName("allow_network")]
        public bool AllowNetwork { get; set; }

        [JsonPropertyName("allow_subprocess")]
        public bool AllowSubprocess { get; set; }

        [JsonPropertyName("memory_budget_mb")]
        public long MemoryBudgetMb { get; set; }

        [JsonPropertyName("pid")]
        public uint? Pid { get; set; }

        [JsonPropertyName("peak_rss_mb")]
        public double PeakRssMb { get; set; }

        [JsonPropertyName("restart_count")]
        public uint RestartCount { get; set; }

        [JsonPropertyName("consecutive_failures")]
        public uint ConsecutiveFailures { get; set; }

        [JsonPropertyName("total_executions")]
        public ulong TotalExecutions { get; set; }

        [JsonPropertyName("last_execution_epoch")]
        public double? LastExecutionEpoch { get; set; }

        [JsonPropertyName("last_duration_ms")]
        public double LastDurationMs { get; set; }

        [JsonPropertyName("current_task")]
        public string? CurrentTask { get; set; }

        [JsonPropertyName("last_error")]
        public string? LastError { get; set; }

        [JsonPropertyName("circuit_breaker_state")]
        public string CircuitBreakerState { get; set; } = "closed";

        [JsonPropertyName("python_version")]
        public string? PythonVersion { get; set; }

        [JsonPropertyName("dependencies")]
        public Dictionary<string, string?>? Dependencies { get; set; }

        public bool IsRunning => State is "ready" or "busy" or "starting";
        public string ToggleEnabledLabel => Enabled ? "Disable" : "Enable";
        public string StateBadge => $"{State.ToUpperInvariant()} ({(Enabled ? "Enabled" : "Disabled")})";
        public string ResourceSummary => Pid.HasValue
            ? $"PID {Pid} | RSS {PeakRssMb:F1}/{MemoryBudgetMb} MB | Restarts: {RestartCount} | Breaker: {CircuitBreakerState}"
            : $"Budget {MemoryBudgetMb} MB | Ops: {Operations.Count} | Restarts: {RestartCount} | Breaker: {CircuitBreakerState}";
        public string ExecutionSummary
        {
            get
            {
                if (!string.IsNullOrWhiteSpace(CurrentTask)) return $"Running: {CurrentTask}";
                if (TotalExecutions > 0) return $"Calls: {TotalExecutions} | Last: {LastDurationMs:F1} ms";
                return "Idle (starts on demand)";
            }
        }
        public string DependencySummary => Dependencies != null && Dependencies.Count > 0
            ? string.Join(", ", System.Linq.Enumerable.Select(Dependencies, kv => $"{kv.Key}={kv.Value ?? "missing"}"))
            : (RequiredPackages.Count > 0 ? $"Required: {string.Join(", ", RequiredPackages)}" : "Stdlib / optional extras");
    }

    /// <summary>Snapshot returned by <c>python.status</c> and <c>python.refresh</c>.</summary>
    public class PythonRuntimeSnapshotDto
    {
        [JsonPropertyName("runtime")]
        public PythonRuntimeInfoDto Runtime { get; set; } = new();

        [JsonPropertyName("workers_dir")]
        public string WorkersDir { get; set; } = string.Empty;

        [JsonPropertyName("max_concurrent_workers")]
        public int MaxConcurrentWorkers { get; set; }

        [JsonPropertyName("active_workers")]
        public int ActiveWorkers { get; set; }

        [JsonPropertyName("manifest_errors")]
        public List<string> ManifestErrors { get; set; } = new();

        [JsonPropertyName("workers")]
        public List<PythonWorkerSummaryDto> Workers { get; set; } = new();
    }

    /// <summary>Installed package versions checked by <c>python.env.check</c>.</summary>
    public class PythonEnvironmentCheckDto
    {
        [JsonPropertyName("runtime_available")]
        public bool RuntimeAvailable { get; set; }

        [JsonPropertyName("python_version")]
        public string? PythonVersion { get; set; }

        [JsonPropertyName("packages")]
        public Dictionary<string, string?> Packages { get; set; } = new();

        [JsonPropertyName("missing_packages")]
        public List<string> MissingPackages { get; set; } = new();
    }

    /// <summary>Detailed worker inspection payload returned by <c>python.worker.inspect</c>.</summary>
    public class PythonWorkerInspectDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("worker")]
        public PythonWorkerSummaryDto? Worker { get; set; }

        [JsonPropertyName("environment")]
        public PythonEnvironmentCheckDto? Environment { get; set; }

        [JsonPropertyName("permissions")]
        public JsonElement Permissions { get; set; }

        [JsonPropertyName("limits")]
        public JsonElement Limits { get; set; }
    }
}

