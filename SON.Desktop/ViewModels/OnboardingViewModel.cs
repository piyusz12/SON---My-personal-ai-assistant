// SON.Desktop/ViewModels/OnboardingViewModel.cs — 8-Step First-Run Personalization Wizard
using System;
using System.Collections.ObjectModel;
using System.Linq;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// Guided 8-step setup wizard allowing any end user to personalize assistant name, owner name,
    /// personality preset, Local/Cloud/Hybrid operating mode, provider key, services, privacy consent, and voice.
    /// </summary>
    public partial class OnboardingViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly INavigationService _navigationService;

        [ObservableProperty]
        [NotifyPropertyChangedFor(nameof(IsStep1))]
        [NotifyPropertyChangedFor(nameof(IsStep2))]
        [NotifyPropertyChangedFor(nameof(IsStep3))]
        [NotifyPropertyChangedFor(nameof(IsStep4))]
        [NotifyPropertyChangedFor(nameof(IsStep5))]
        [NotifyPropertyChangedFor(nameof(IsStep6))]
        [NotifyPropertyChangedFor(nameof(IsStep7))]
        [NotifyPropertyChangedFor(nameof(IsStep8))]
        [NotifyPropertyChangedFor(nameof(StepHeaderTitle))]
        [NotifyPropertyChangedFor(nameof(CanGoBack))]
        [NotifyPropertyChangedFor(nameof(CanGoNext))]
        private int currentStep = 1;

        [ObservableProperty] private string ownerDisplayName = "Owner";
        [ObservableProperty] private string assistantName = "Assistant";
        [ObservableProperty] private string assistantAliasesCsv = string.Empty;
        [ObservableProperty] private string assistantGreeting = "Hello! What should we work on today?";
        [ObservableProperty] private string selectedPersonalityPreset = "friendly";
        [ObservableProperty] private string selectedOperatingMode = "local_only";
        [ObservableProperty] private string selectedDefaultAgentMode = "task";
        [ObservableProperty] private string selectedProviderId = "ollama_local";
        [ObservableProperty] private string providerApiKey = string.Empty;
        [ObservableProperty] private bool voiceEnabled = true;
        [ObservableProperty] private string favoriteAppsCsv = "VS Code, Browser, Terminal";
        [ObservableProperty] private string workContext = string.Empty;
        [ObservableProperty] private bool memoryEnabled = true;
        [ObservableProperty] private bool confirmBeforeCloud = true;
        [ObservableProperty] private bool redactSensitiveContext = true;
        [ObservableProperty] private string statusMessage = string.Empty;
        [ObservableProperty] private bool isBusy = false;

        public ObservableCollection<string> PersonalityPresets { get; } = new()
        {
            "friendly", "professional", "concise", "analytical", "creative", "technical", "supportive"
        };

        public ObservableCollection<string> OperatingModes { get; } = new()
        {
            "local_only", "hybrid", "cloud_powered"
        };

        public ObservableCollection<string> AgentModes { get; } = new()
        {
            "ask", "research", "task", "computer_use", "automation", "developer"
        };

        public ObservableCollection<string> ProviderIds { get; } = new()
        {
            "ollama_local", "openai_cloud", "anthropic_cloud", "gemini_cloud", "lmstudio_local"
        };

        public bool IsStep1 => CurrentStep == 1;
        public bool IsStep2 => CurrentStep == 2;
        public bool IsStep3 => CurrentStep == 3;
        public bool IsStep4 => CurrentStep == 4;
        public bool IsStep5 => CurrentStep == 5;
        public bool IsStep6 => CurrentStep == 6;
        public bool IsStep7 => CurrentStep == 7;
        public bool IsStep8 => CurrentStep == 8;
        public bool CanGoBack => CurrentStep > 1;
        public bool CanGoNext => CurrentStep < 8;

        public string StepHeaderTitle => CurrentStep switch
        {
            1 => "Step 1 of 8 — Welcome to SON — Sentient Operating Nexus",
            2 => "Step 2 of 8 — Name Your Assistant",
            3 => "Step 3 of 8 — Personality & Style",
            4 => "Step 4 of 8 — Local & Cloud Intelligence Mode",
            5 => "Step 5 of 8 — Work Context & Favorite Tools",
            6 => "Step 6 of 8 — Privacy & Memory Consent",
            7 => "Step 7 of 8 — Default Agent Mode & Voice",
            8 => "Step 8 of 8 — Review & Launch Workspace",
            _ => "Assistant Setup"
        };

        public event EventHandler<ProfileRecordDto>? OnboardingFinished;

        public OnboardingViewModel(IIpcClient ipcClient, INavigationService navigationService)
        {
            _ipcClient = ipcClient;
            _navigationService = navigationService;
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = LoadActiveProfileStateAsync();
        }

        [RelayCommand]
        public async Task LoadActiveProfileStateAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var prof = await _ipcClient.GetActiveProfileAsync();
            if (prof == null) return;
            UiThread.Run(() =>
            {
                OwnerDisplayName = prof.OwnerDisplayName;
                AssistantName = prof.Identity.Name;
                AssistantAliasesCsv = string.Join(", ", prof.Identity.Aliases);
                AssistantGreeting = prof.Identity.Greeting;
                SelectedPersonalityPreset = prof.Personality.Preset;
                SelectedOperatingMode = prof.OperatingMode;
                SelectedDefaultAgentMode = prof.DefaultAgentMode;
                VoiceEnabled = prof.Voice.Enabled;
                MemoryEnabled = prof.Privacy.MemoryEnabled;
                ConfirmBeforeCloud = prof.Privacy.ConfirmBeforeCloud;
                RedactSensitiveContext = prof.Privacy.RedactSensitiveContext;
                WorkContext = prof.WorkContext;
                if (prof.Onboarding.CurrentStep is >= 1 and <= 8 && !prof.Onboarding.Completed)
                    CurrentStep = prof.Onboarding.CurrentStep;
            });
        }

        [RelayCommand]
        public void NextStep()
        {
            if (CurrentStep < 8)
            {
                CurrentStep++;
                _ = SaveProgressAsync(completed: false, skipped: false);
            }
        }

        [RelayCommand]
        public void PreviousStep()
        {
            if (CurrentStep > 1)
                CurrentStep--;
        }

        [RelayCommand]
        public async Task CompleteOnboardingAsync()
        {
            await SaveProgressAsync(completed: true, skipped: false);
            _navigationService.NavigateTo(NavigationPage.Home);
        }

        [RelayCommand]
        public async Task SkipOnboardingAsync()
        {
            await SaveProgressAsync(completed: false, skipped: true);
            _navigationService.NavigateTo(NavigationPage.Home);
        }

        private async Task SaveProgressAsync(bool completed, bool skipped)
        {
            IsBusy = true;
            try
            {
                var aliases = AssistantAliasesCsv
                    .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
                    .ToList();
                var apps = FavoriteAppsCsv
                    .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
                    .ToList();

                var payload = new
                {
                    owner_display_name = string.IsNullOrWhiteSpace(OwnerDisplayName) ? "Owner" : OwnerDisplayName.Trim(),
                    assistant_name = string.IsNullOrWhiteSpace(AssistantName) ? "Assistant" : AssistantName.Trim(),
                    identity = new AssistantIdentityDto
                    {
                        Name = string.IsNullOrWhiteSpace(AssistantName) ? "Assistant" : AssistantName.Trim(),
                        Aliases = aliases,
                        Greeting = AssistantGreeting,
                    },
                    personality_preset = SelectedPersonalityPreset,
                    operating_mode = SelectedOperatingMode,
                    default_agent_mode = SelectedDefaultAgentMode,
                    voice = new VoicePreferencesDto { Enabled = VoiceEnabled },
                    privacy = new PrivacySettingsDto
                    {
                        MemoryEnabled = MemoryEnabled,
                        AllowCloudConversations = SelectedOperatingMode != "local_only",
                        RedactSensitiveContext = RedactSensitiveContext,
                        ConfirmBeforeCloud = ConfirmBeforeCloud,
                    },
                    favorite_apps = apps,
                    work_context = WorkContext,
                    current_step = CurrentStep,
                    completed,
                    skipped,
                    provider_id = SelectedProviderId == "ollama_local" ? null : SelectedProviderId,
                    provider_api_key = string.IsNullOrWhiteSpace(ProviderApiKey) ? null : ProviderApiKey.Trim(),
                };

                var updated = await _ipcClient.UpdateOnboardingAsync(payload);
                ProviderApiKey = string.Empty; // scrub API key from ViewModel memory after DPAPI persistence
                if (updated != null)
                {
                    StatusMessage = completed
                        ? $"Setup complete! {updated.Identity.Name} is ready."
                        : "Onboarding progress saved.";
                    if (completed || skipped)
                        OnboardingFinished?.Invoke(this, updated);
                }
            }
            catch (Exception ex)
            {
                StatusMessage = $"Unable to save setup: {ex.Message}";
            }
            finally
            {
                IsBusy = false;
            }
        }
    }
}
