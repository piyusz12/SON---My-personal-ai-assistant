// SON.Desktop/Models/IpcMessages.cs — Strongly-typed IPC DTOs matching IPC_PROTOCOL.md
using System;
using System.Collections.Generic;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace SON.Desktop.Models
{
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

    public class HandshakeResult
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("user_id")]
        public string UserId { get; set; } = string.Empty;

        [JsonPropertyName("session_id")]
        public string SessionId { get; set; } = string.Empty;

        [JsonPropertyName("server_version")]
        public string ServerVersion { get; set; } = string.Empty;

        [JsonPropertyName("active_model")]
        public string ActiveModel { get; set; } = string.Empty;

        [JsonPropertyName("features_enabled")]
        public List<string> FeaturesEnabled { get; set; } = new();
    }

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
    }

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
    }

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

        [JsonPropertyName("created_at")]
        public string CreatedAt { get; set; } = string.Empty;
    }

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

    public class RuntimeStatusDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("limits")]
        public RuntimeLimitsDto Limits { get; set; } = new();
    }

    public class ModelListResultDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("active_model")]
        public string ActiveModel { get; set; } = string.Empty;

        [JsonPropertyName("models")]
        public List<string> Models { get; set; } = new();
    }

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

    public class VoiceDevicesResultDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("devices")]
        public List<AudioDeviceDto> Devices { get; set; } = new();

        [JsonPropertyName("state")]
        public string State { get; set; } = "Idle";

        [JsonPropertyName("piper_available")]
        public bool PiperAvailable { get; set; }
    }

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
    }

    public class SttCapabilitiesResultDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = string.Empty;

        [JsonPropertyName("capabilities")]
        public SttCapabilityReportDto Capabilities { get; set; } = new();

        [JsonPropertyName("sapi_voices")]
        public List<string> SapiVoices { get; set; } = new();
    }
}

