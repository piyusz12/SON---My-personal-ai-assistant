// SON.Desktop/ViewModels/GoalsProjectsViewModel.cs — Coworker Projects, Goals & Milestones ViewModel
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Linq;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public partial class GoalsProjectsViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;

        [ObservableProperty] private string newProjectName = string.Empty;
        [ObservableProperty] private string newProjectWorkspace = string.Empty;
        [ObservableProperty] private string newProjectDescription = string.Empty;
        [ObservableProperty] private ProjectDto? selectedProject;

        [ObservableProperty] private string newGoalTitle = string.Empty;
        [ObservableProperty] private string newGoalDescription = string.Empty;
        [ObservableProperty] private GoalDto? selectedGoal;

        [ObservableProperty] private string newMilestoneTitle = string.Empty;
        [ObservableProperty] private string generatedPlanPreview = string.Empty;
        [ObservableProperty] private string statusMessage = string.Empty;

        public ObservableCollection<ProjectDto> Projects { get; } = new();
        public ObservableCollection<GoalDto> Goals { get; } = new();

        public GoalsProjectsViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = RefreshAllAsync();
        }

        [RelayCommand]
        public async Task RefreshAllAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var projects = await _ipcClient.ListProjectsAsync();
            var goals = await _ipcClient.ListGoalsAsync();
            UiThread.Run(() =>
            {
                Projects.Clear();
                foreach (var p in projects) Projects.Add(p);
                SelectedProject ??= Projects.FirstOrDefault();

                Goals.Clear();
                foreach (var g in goals) Goals.Add(g);
                if (SelectedGoal != null)
                    SelectedGoal = Goals.FirstOrDefault(g => g.GoalId == SelectedGoal.GoalId) ?? Goals.FirstOrDefault();
                else
                    SelectedGoal = Goals.FirstOrDefault();
            });
        }

        [RelayCommand]
        public async Task CreateProjectAsync()
        {
            if (string.IsNullOrWhiteSpace(NewProjectName)) return;
            var created = await _ipcClient.CreateProjectAsync(NewProjectName.Trim(), NewProjectDescription.Trim(),
                string.IsNullOrWhiteSpace(NewProjectWorkspace) ? null : NewProjectWorkspace.Trim());
            if (created != null)
            {
                StatusMessage = $"Created project '{created.Name}'.";
                NewProjectName = string.Empty;
                NewProjectDescription = string.Empty;
                await RefreshAllAsync();
                SelectedProject = Projects.FirstOrDefault(p => p.ProjectId == created.ProjectId);
            }
        }

        [RelayCommand]
        public async Task CreateGoalAsync()
        {
            if (string.IsNullOrWhiteSpace(NewGoalTitle)) return;
            var created = await _ipcClient.CreateGoalAsync(NewGoalTitle.Trim(), NewGoalDescription.Trim(), SelectedProject?.ProjectId);
            if (created != null)
            {
                StatusMessage = $"Created goal '{created.Title}'.";
                NewGoalTitle = string.Empty;
                NewGoalDescription = string.Empty;
                await RefreshAllAsync();
                SelectedGoal = Goals.FirstOrDefault(g => g.GoalId == created.GoalId);
            }
        }

        [RelayCommand]
        public async Task AddMilestoneAsync()
        {
            if (SelectedGoal == null || string.IsNullOrWhiteSpace(NewMilestoneTitle)) return;
            var ms = await _ipcClient.AddMilestoneAsync(SelectedGoal.GoalId, NewMilestoneTitle.Trim());
            if (ms != null)
            {
                StatusMessage = $"Added milestone '{ms.Title}'.";
                NewMilestoneTitle = string.Empty;
                await RefreshAllAsync();
            }
        }

        [RelayCommand]
        public async Task CompleteMilestoneAsync(MilestoneDto? milestone)
        {
            if (milestone == null) return;
            var updated = await _ipcClient.CompleteMilestoneAsync(milestone.MilestoneId);
            if (updated != null)
            {
                StatusMessage = $"Milestone completed · Goal progress: {updated.ProgressPercent:F0}%.";
                await RefreshAllAsync();
            }
        }

        [RelayCommand]
        public async Task GeneratePlanBlueprintAsync()
        {
            if (SelectedGoal == null) return;
            var plan = await _ipcClient.ConvertGoalToPlanAsync(SelectedGoal.GoalId);
            if (plan != null)
            {
                var lines = plan.Steps.Select(s => $"{s.StepIndex}. {s.Title} ({s.ExpectedOutcome})");
                GeneratedPlanPreview = string.Join("\n", lines);
                StatusMessage = $"Generated {plan.Steps.Count} step(s) for '{plan.GoalTitle}'.";
            }
        }
    }
}
