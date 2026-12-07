// SON.Desktop/ViewModels/SkillsViewModel.cs — Declarative & Python Worker Skills Catalog ViewModel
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
    public partial class SkillsViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;

        [ObservableProperty] private string newSkillId = "code-reviewer";
        [ObservableProperty] private string newSkillName = "Focused Code Reviewer";
        [ObservableProperty] private string newSkillDescription = "Adds concise security and correctness checks to code reviews.";
        [ObservableProperty] private string newSkillTriggersCsv = "review, bug, audit";
        [ObservableProperty] private string newSkillInstructions = "Identify potential race conditions, null/uninitialized paths, and missing tests concisely.";
        [ObservableProperty] private string statusMessage = string.Empty;

        public ObservableCollection<SkillRecordDto> Skills { get; } = new();

        public SkillsViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = RefreshSkillsAsync();
        }

        [RelayCommand]
        public async Task RefreshSkillsAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var items = await _ipcClient.ListSkillsAsync();
            UiThread.Run(() =>
            {
                Skills.Clear();
                foreach (var s in items) Skills.Add(s);
                StatusMessage = $"Loaded {Skills.Count} declarative & workspace skills.";
            });
        }

        [RelayCommand]
        public async Task ToggleSkillAsync(SkillRecordDto? skill)
        {
            if (skill == null) return;
            bool next = !skill.Enabled;
            if (await _ipcClient.SetSkillEnabledAsync(skill.SkillId, next))
            {
                StatusMessage = $"Skill '{skill.Name}' {(next ? "enabled" : "disabled")}.";
                await RefreshSkillsAsync();
            }
        }

        [RelayCommand]
        public async Task InstallSkillAsync()
        {
            if (string.IsNullOrWhiteSpace(NewSkillId) || string.IsNullOrWhiteSpace(NewSkillInstructions))
            {
                StatusMessage = "Skill ID and instructions are required.";
                return;
            }
            var triggers = NewSkillTriggersCsv
                .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
                .ToList();
            var installed = await _ipcClient.InstallSkillAsync(
                NewSkillId.Trim(),
                string.IsNullOrWhiteSpace(NewSkillName) ? NewSkillId.Trim() : NewSkillName.Trim(),
                NewSkillDescription.Trim(),
                NewSkillInstructions.Trim(),
                triggers,
                new() { "read_only" });
            if (installed != null)
            {
                StatusMessage = $"Installed profile skill '{installed.Name}'.";
                await RefreshSkillsAsync();
            }
        }

        [RelayCommand]
        public async Task DeleteSkillAsync(SkillRecordDto? skill)
        {
            if (skill == null || !skill.IsProfileOwned) return;
            if (await _ipcClient.DeleteSkillAsync(skill.SkillId))
            {
                StatusMessage = $"Deleted skill '{skill.Name}'.";
                await RefreshSkillsAsync();
            }
        }
    }
}
