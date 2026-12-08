// SON.Desktop/Models/V5PlatformModels.cs — Strongly-typed DTOs for SON V5.0 Profiles,
// Providers, Connectors, Privacy Controls, Onboarding Wizard, Skills, and Honest Usage Metrics.
using System.Collections.Generic;
using System.Text.Json.Serialization;

namespace SON.Desktop.Models
{
    public class AssistantIdentityDto
    {
        [JsonPropertyName("name")]
        public string Name { get; set; } = "Assistant";

        [JsonPropertyName("aliases")]
        public List<string> Aliases { get; set; } = new();

        [JsonPropertyName("avatar")]
        public string Avatar { get; set; } = "spark";

        [JsonPropertyName("description")]
        public string Description { get; set; } = string.Empty;

        [JsonPropertyName("self_reference")]
        public string SelfReference { get; set; } = "first_person";

        [JsonPropertyName("greeting")]
        public string Greeting { get; set; } = "Hello, how can I help?";
    }

    public class PersonalityProfileDto
    {
        [JsonPropertyName("preset")]
        public string Preset { get; set; } = "professional";

        [JsonPropertyName("custom_instructions")]
        public string CustomInstructions { get; set; } = string.Empty;
    }

    public class CommunicationStyleDto
    {
        [JsonPropertyName("response_length")]
        public string ResponseLength { get; set; } = "balanced";

        [JsonPropertyName("formality")]
        public string Formality { get; set; } = "neutral";

        [JsonPropertyName("technical_depth")]
        public string TechnicalDepth { get; set; } = "adaptive";

        [JsonPropertyName("preferred_language")]
        public string PreferredLanguage { get; set; } = "English";

        [JsonPropertyName("formatting")]
        public string Formatting { get; set; } = "markdown";

        [JsonPropertyName("use_examples")]
        public bool UseExamples { get; set; } = true;

        [JsonPropertyName("proactive_suggestions")]
        public bool ProactiveSuggestions { get; set; } = true;
    }

    public class VoicePreferencesDto
    {
        [JsonPropertyName("enabled")]
        public bool Enabled { get; set; }

        [JsonPropertyName("voice_id")]
        public string VoiceId { get; set; } = "default";

        [JsonPropertyName("speaking_rate")]
        public double SpeakingRate { get; set; } = 1.0;

        [JsonPropertyName("wake_word")]
        public string? WakeWord { get; set; }
    }

    public class PrivacySettingsDto
    {
        [JsonPropertyName("memory_enabled")]
        public bool MemoryEnabled { get; set; } = true;

        [JsonPropertyName("allow_cloud_conversations")]
        public bool AllowCloudConversations { get; set; }

        [JsonPropertyName("allow_cloud_files")]
        public bool AllowCloudFiles { get; set; }

        [JsonPropertyName("allow_cloud_images")]
        public bool AllowCloudImages { get; set; }

        [JsonPropertyName("allow_cloud_memory")]
        public bool AllowCloudMemory { get; set; }

        [JsonPropertyName("redact_sensitive_context")]
        public bool RedactSensitiveContext { get; set; } = true;

        [JsonPropertyName("confirm_before_cloud")]
        public bool ConfirmBeforeCloud { get; set; } = true;

        [JsonPropertyName("share_usage_telemetry")]
        public bool ShareUsageTelemetry { get; set; }
    }

    public class OnboardingStateDto
    {
        [JsonPropertyName("completed")]
        public bool Completed { get; set; }

        [JsonPropertyName("skipped")]
        public bool Skipped { get; set; }

        [JsonPropertyName("current_step")]
        public int CurrentStep { get; set; } = 1;

        [JsonPropertyName("completed_steps")]
        public List<int> CompletedSteps { get; set; } = new();
    }

    public class ProfileRecordDto
    {
        [JsonPropertyName("profile_id")]
        public string ProfileId { get; set; } = "prof_default";

        [JsonPropertyName("owner_id")]
        public string OwnerId { get; set; } = "usr_primary";

        [JsonPropertyName("owner_display_name")]
        public string OwnerDisplayName { get; set; } = "Owner";

        [JsonPropertyName("identity")]
        public AssistantIdentityDto Identity { get; set; } = new();

        [JsonPropertyName("personality")]
        public PersonalityProfileDto Personality { get; set; } = new();

        [JsonPropertyName("communication")]
        public CommunicationStyleDto Communication { get; set; } = new();

        [JsonPropertyName("voice")]
        public VoicePreferencesDto Voice { get; set; } = new();

        [JsonPropertyName("operating_mode")]
        public string OperatingMode { get; set; } = "local_only";

        [JsonPropertyName("default_agent_mode")]
        public string DefaultAgentMode { get; set; } = "ask";

        [JsonPropertyName("privacy")]
        public PrivacySettingsDto Privacy { get; set; } = new();

        [JsonPropertyName("onboarding")]
        public OnboardingStateDto Onboarding { get; set; } = new();

        [JsonPropertyName("favorite_apps")]
        public List<string> FavoriteApps { get; set; } = new();

        [JsonPropertyName("work_context")]
        public string WorkContext { get; set; } = string.Empty;

        [JsonPropertyName("project_context")]
        public string ProjectContext { get; set; } = string.Empty;
    }

    public class ProfileSummaryDto
    {
        [JsonPropertyName("profile_id")]
        public string ProfileId { get; set; } = string.Empty;

        [JsonPropertyName("owner_id")]
        public string OwnerId { get; set; } = string.Empty;

        [JsonPropertyName("owner_display_name")]
        public string OwnerDisplayName { get; set; } = string.Empty;

        [JsonPropertyName("assistant_name")]
        public string AssistantName { get; set; } = string.Empty;

        [JsonPropertyName("preset")]
        public string Preset { get; set; } = "professional";

        [JsonPropertyName("operating_mode")]
        public string OperatingMode { get; set; } = "local_only";

        [JsonPropertyName("onboarding_completed")]
        public bool OnboardingCompleted { get; set; }

        [JsonPropertyName("is_active")]
        public bool IsActive { get; set; }

        public string DisplayLabel => $"{AssistantName} ({OwnerDisplayName})";
    }

    public class ProfileListResultDto
    {
        [JsonPropertyName("active_profile_id")]
        public string ActiveProfileId { get; set; } = "prof_default";

        [JsonPropertyName("active_profile")]
        public ProfileRecordDto? ActiveProfile { get; set; }

        [JsonPropertyName("profiles")]
        public List<ProfileSummaryDto> Profiles { get; set; } = new();
    }

    public class ProviderConfigDto
    {
        [JsonPropertyName("provider_id")]
        public string ProviderId { get; set; } = "ollama_local";

        [JsonPropertyName("kind")]
        public string Kind { get; set; } = "ollama";

        [JsonPropertyName("display_name")]
        public string DisplayName { get; set; } = "Ollama (Local)";

        [JsonPropertyName("base_url")]
        public string? BaseUrl { get; set; } = "http://localhost:11434";

        [JsonPropertyName("enabled")]
        public bool Enabled { get; set; } = true;

        [JsonPropertyName("is_primary")]
        public bool IsPrimary { get; set; }

        [JsonPropertyName("priority")]
        public int Priority { get; set; } = 1;

        [JsonPropertyName("default_model")]
        public string DefaultModel { get; set; } = "llama3.2:latest";

        [JsonPropertyName("fallback_provider_id")]
        public string? FallbackProviderId { get; set; }

        [JsonPropertyName("allow_explicit_fallback")]
        public bool AllowExplicitFallback { get; set; }

        [JsonPropertyName("daily_budget_usd")]
        public double? DailyBudgetUsd { get; set; }

        [JsonPropertyName("monthly_budget_usd")]
        public double? MonthlyBudgetUsd { get; set; }

        [JsonPropertyName("daily_token_limit")]
        public ulong? DailyTokenLimit { get; set; }

        [JsonPropertyName("is_local")]
        public bool IsLocal { get; set; }

        [JsonPropertyName("has_api_key")]
        public bool HasApiKey { get; set; }

        public string ScopeBadge => IsLocal ? "LOCAL" : "CLOUD";
        public string KeyBadge => IsLocal ? "No key needed" : (HasApiKey ? "DPAPI Key Stored" : "Key Missing");
    }

    public class ProviderListResultDto
    {
        [JsonPropertyName("active_provider_id")]
        public string ActiveProviderId { get; set; } = "ollama_local";

        [JsonPropertyName("task_routing")]
        public Dictionary<string, string> TaskRouting { get; set; } = new();

        [JsonPropertyName("providers")]
        public List<ProviderConfigDto> Providers { get; set; } = new();

        [JsonPropertyName("pricing_catalog_updated_at")]
        public string PricingCatalogUpdatedAt { get; set; } = string.Empty;
    }

    public class ProviderHealthReportDto
    {
        [JsonPropertyName("provider_id")]
        public string ProviderId { get; set; } = string.Empty;

        [JsonPropertyName("healthy")]
        public bool Healthy { get; set; }

        [JsonPropertyName("reachable")]
        public bool Reachable { get; set; }

        [JsonPropertyName("credentials_present")]
        public bool CredentialsPresent { get; set; }

        [JsonPropertyName("models_discovered")]
        public int ModelsDiscovered { get; set; }

        [JsonPropertyName("latency_ms")]
        public double LatencyMs { get; set; }

        [JsonPropertyName("message")]
        public string Message { get; set; } = string.Empty;
    }

    public class ProviderUsageStatsDto
    {
        [JsonPropertyName("provider_id")]
        public string ProviderId { get; set; } = string.Empty;

        [JsonPropertyName("request_count")]
        public ulong RequestCount { get; set; }

        [JsonPropertyName("error_count")]
        public ulong ErrorCount { get; set; }

        [JsonPropertyName("input_tokens")]
        public ulong InputTokens { get; set; }

        [JsonPropertyName("output_tokens")]
        public ulong OutputTokens { get; set; }

        [JsonPropertyName("estimated_cost_usd")]
        public double EstimatedCostUsd { get; set; }

        [JsonPropertyName("daily_cost_usd")]
        public double DailyCostUsd { get; set; }

        [JsonPropertyName("last_latency_ms")]
        public double LastLatencyMs { get; set; }

        public string SummaryLine =>
            $"{ProviderId}: {RequestCount} reqs | {InputTokens + OutputTokens:N0} toks | ${EstimatedCostUsd:F4} USD | Last {LastLatencyMs:F0} ms";
    }

    public class ConnectorSummaryDto
    {
        [JsonPropertyName("connector_id")]
        public string ConnectorId { get; set; } = string.Empty;

        [JsonPropertyName("kind")]
        public string Kind { get; set; } = string.Empty;

        [JsonPropertyName("display_name")]
        public string DisplayName { get; set; } = string.Empty;

        [JsonPropertyName("base_url")]
        public string BaseUrl { get; set; } = string.Empty;

        [JsonPropertyName("client_id")]
        public string ClientId { get; set; } = string.Empty;

        [JsonPropertyName("enabled")]
        public bool Enabled { get; set; }

        [JsonPropertyName("read_only")]
        public bool ReadOnly { get; set; }

        [JsonPropertyName("account_label")]
        public string? AccountLabel { get; set; }

        [JsonPropertyName("last_status")]
        public string LastStatus { get; set; } = "disconnected";

        [JsonPropertyName("connected")]
        public bool Connected { get; set; }

        [JsonPropertyName("granted_scopes")]
        public List<string> GrantedScopes { get; set; } = new();

        [JsonPropertyName("expires_at_utc")]
        public string? ExpiresAtUtc { get; set; }

        [JsonPropertyName("has_refresh_token")]
        public bool HasRefreshToken { get; set; }

        [JsonPropertyName("reauth_required")]
        public bool ReauthRequired { get; set; }

        [JsonPropertyName("permission_tier")]
        public string PermissionTier { get; set; } = "read_only";

        [JsonPropertyName("allowed_operations")]
        public List<string> AllowedOperations { get; set; } = new();

        public string ScopesSummary => GrantedScopes.Count > 0 ? string.Join(", ", GrantedScopes) : "None";

        public string StatusBadge => ReauthRequired
            ? "Re-auth Required"
            : (Connected
                ? (ReadOnly || PermissionTier == "read_only"
                    ? $"Connected ({AccountLabel ?? "Active"}) · Read-Only"
                    : PermissionTier == "allow_specific_actions"
                        ? $"Connected ({AccountLabel ?? "Active"}) · Scoped"
                        : $"Connected ({AccountLabel ?? "Active"}) · Ask Every Time")
                : "Disconnected");
    }

    public class OAuthPkceBeginDto
    {
        [JsonPropertyName("connector_id")]
        public string ConnectorId { get; set; } = string.Empty;

        [JsonPropertyName("session_id")]
        public string SessionId { get; set; } = string.Empty;

        [JsonPropertyName("state")]
        public string State { get; set; } = string.Empty;

        [JsonPropertyName("authorize_url")]
        public string AuthorizeUrl { get; set; } = string.Empty;

        [JsonPropertyName("redirect_uri")]
        public string RedirectUri { get; set; } = string.Empty;
    }

    public class OAuthLoopbackStatusDto
    {
        [JsonPropertyName("status")]
        public string Status { get; set; } = "not_found";

        [JsonPropertyName("session_id")]
        public string? SessionId { get; set; }

        [JsonPropertyName("connector_id")]
        public string? ConnectorId { get; set; }

        [JsonPropertyName("redirect_uri")]
        public string? RedirectUri { get; set; }

        [JsonPropertyName("account_label")]
        public string? AccountLabel { get; set; }

        [JsonPropertyName("error")]
        public string? Error { get; set; }

        [JsonPropertyName("reauth_required")]
        public bool ReauthRequired { get; set; }
    }

    public class SkillRecordDto
    {
        [JsonPropertyName("skill_id")]
        public string SkillId { get; set; } = string.Empty;

        [JsonPropertyName("name")]
        public string Name { get; set; } = string.Empty;

        [JsonPropertyName("description")]
        public string Description { get; set; } = string.Empty;

        [JsonPropertyName("source_scope")]
        public string SourceScope { get; set; } = "profile";

        [JsonPropertyName("enabled")]
        public bool Enabled { get; set; }

        [JsonPropertyName("triggers")]
        public List<string> Triggers { get; set; } = new();

        [JsonPropertyName("permissions")]
        public List<string> Permissions { get; set; } = new();

        [JsonPropertyName("instructions")]
        public string Instructions { get; set; } = string.Empty;

        public string ToggleLabel => Enabled ? "Disable" : "Enable";
        public string ScopeBadge => $"{SourceScope.ToUpperInvariant()} · {(Enabled ? "Enabled" : "Disabled")}";
        public bool IsProfileOwned => SourceScope == "profile";
    }
}
