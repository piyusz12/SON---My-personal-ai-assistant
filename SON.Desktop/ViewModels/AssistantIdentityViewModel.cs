// SON.Desktop/ViewModels/AssistantIdentityViewModel.cs — Multi-Profile & Assistant Customization ViewModel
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
    public partial class AssistantIdentityViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly IConfirmationService? _confirmationService;

        [ObservableProperty] private ProfileSummaryDto? selectedProfileSummary;
        [ObservableProperty] private string activeProfileId = "prof_default";
        [ObservableProperty] private string ownerId = "usr_primary";
        [ObservableProperty] private string ownerDisplayName = "Owner";
        [ObservableProperty] private string assistantName = "Assistant";
        [ObservableProperty] private string aliasesCsv = string.Empty;
        [ObservableProperty] private string greeting = string.Empty;
        [ObservableProperty] private string description = string.Empty;
        [ObservableProperty] private string selectedPreset = "professional";
        [ObservableProperty] private string customInstructions = string.Empty;
        [ObservableProperty] private string selectedResponseLength = "balanced";
        [ObservableProperty] private string selectedFormality = "neutral";

        // Create new independent profile form
        [ObservableProperty] private string newAssistantName = "Nova";
        [ObservableProperty] private string newOwnerName = "User";
        [ObservableProperty] private string newPreset = "analytical";
        [ObservableProperty] private string statusMessage = string.Empty;
        [ObservableProperty] private bool isBusy = false;

        public ObservableCollection<ProfileSummaryDto> Profiles { get; } = new();
        public ObservableCollection<string> Presets { get; } = new()
        {
            "professional", "friendly", "concise", "analytical", "creative", "technical", "research_oriented", "supportive", "custom"
        };
        public ObservableCollection<string> ResponseLengths { get; } = new() { "brief", "balanced", "detailed" };
        public ObservableCollection<string> FormalityLevels { get; } = new() { "casual", "neutral", "formal" };

        public event EventHandler<ProfileRecordDto>? ActiveProfileChanged;

        public AssistantIdentityViewModel(IIpcClient ipcClient, IConfirmationService? confirmationService = null)
        {
            _ipcClient = ipcClient;
            _confirmationService = confirmationService;
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = LoadProfilesAsync();
        }

        [RelayCommand]
        public async Task LoadProfilesAsync()
        {
            if (!_ipcClient.IsConnected) return;
            IsBusy = true;
            try
            {
                var list = await _ipcClient.ListProfilesAsync();
                if (list == null) return;
                UiThread.Run(() =>
                {
                    Profiles.Clear();
                    foreach (var p in list.Profiles) Profiles.Add(p);
                    ActiveProfileId = list.ActiveProfileId;
                    SelectedProfileSummary = Profiles.FirstOrDefault(p => p.IsActive);
                    if (list.ActiveProfile != null) ApplyRecord(list.ActiveProfile);
                });
            }
            finally { IsBusy = false; }
        }

        [RelayCommand]
        public async Task SwitchProfileAsync(ProfileSummaryDto? summary)
        {
            var target = summary ?? SelectedProfileSummary;
            if (target == null) return;
            var switched = await _ipcClient.SwitchProfileAsync(target.ProfileId);
            if (switched != null)
            {
                StatusMessage = $"Switched active workspace to '{switched.Identity.Name}' ({switched.OwnerDisplayName}).";
                await LoadProfilesAsync();
                ActiveProfileChanged?.Invoke(this, switched);
            }
        }

        [RelayCommand]
        public async Task CreateProfileAsync()
        {
            if (string.IsNullOrWhiteSpace(NewAssistantName)) return;
            var created = await _ipcClient.CreateProfileAsync(NewAssistantName.Trim(), NewOwnerName.Trim(), NewPreset, "local_only");
            if (created != null)
            {
                StatusMessage = $"Created independent assistant profile '{created.Identity.Name}' ({created.ProfileId}).";
                await LoadProfilesAsync();
                ActiveProfileChanged?.Invoke(this, created);
            }
        }

        [RelayCommand]
        public async Task SaveIdentityAsync()
        {
            if (string.IsNullOrWhiteSpace(AssistantName))
            {
                StatusMessage = "Assistant name cannot be empty.";
                return;
            }
            var aliases = AliasesCsv.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries).ToList();
            var updated = await _ipcClient.RenameAssistantAsync(AssistantName.Trim(), aliases, ActiveProfileId);
            var saved = await _ipcClient.UpdateOnboardingAsync(new
            {
                profile_id = ActiveProfileId,
                owner_display_name = OwnerDisplayName.Trim(),
                assistant_name = AssistantName.Trim(),
                identity = new AssistantIdentityDto
                {
                    Name = AssistantName.Trim(),
                    Aliases = aliases,
                    Greeting = Greeting,
                    Description = Description,
                },
                personality = new PersonalityProfileDto
                {
                    Preset = SelectedPreset,
                    CustomInstructions = CustomInstructions,
                },
                communication = new CommunicationStyleDto
                {
                    ResponseLength = SelectedResponseLength,
                    Formality = SelectedFormality,
                }
            });
            if (saved != null || updated != null)
            {
                var eff = saved ?? updated!;
                StatusMessage = $"Saved identity '{eff.Identity.Name}' (immutable profile ID '{eff.ProfileId}' preserved).";
                await LoadProfilesAsync();
                ActiveProfileChanged?.Invoke(this, eff);
            }
        }

        [RelayCommand]
        public async Task DeleteSelectedProfileAsync()
        {
            if (Profiles.Count <= 1)
            {
                StatusMessage = "At least one active profile must remain.";
                return;
            }
            var target = SelectedProfileSummary;
            if (target == null) return;
            if (_confirmationService != null)
            {
                bool ok = await _confirmationService.ConfirmAsync(
                    "Delete Assistant Profile",
                    $"Permanently delete profile '{target.AssistantName}' ({target.ProfileId}), its memory DBs, and purge its DPAPI vault?",
                    "Delete Profile",
                    isDanger: true);
                if (!ok) return;
            }
            var (okDel, msg) = await _ipcClient.DeleteProfileAsync(target.ProfileId, confirmed: true);
            StatusMessage = msg;
            if (okDel) await LoadProfilesAsync();
        }

        private void ApplyRecord(ProfileRecordDto rec)
        {
            ActiveProfileId = rec.ProfileId;
            OwnerId = rec.OwnerId;
            OwnerDisplayName = rec.OwnerDisplayName;
            AssistantName = rec.Identity.Name;
            AliasesCsv = string.Join(", ", rec.Identity.Aliases);
            Greeting = rec.Identity.Greeting;
            Description = rec.Identity.Description;
            SelectedPreset = rec.Personality.Preset;
            CustomInstructions = rec.Personality.CustomInstructions;
            SelectedResponseLength = rec.Communication.ResponseLength;
            SelectedFormality = rec.Communication.Formality;
        }
    }
}
