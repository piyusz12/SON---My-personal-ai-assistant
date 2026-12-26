// SON.Desktop/ViewModels/GoalsProjectsViewModel.cs — SON V8.0 Goals, Projects, Task DAG, Artifacts, Decisions & Digest ViewModel
using System;
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.IO;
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
        [ObservableProperty] private ProjectDetailDto? selectedProjectDetail;
        [ObservableProperty] private int selectedAutonomyLevel = 1;

        [ObservableProperty] private string newGoalTitle = string.Empty;
        [ObservableProperty] private string newGoalDescription = string.Empty;
        [ObservableProperty] private GoalDto? selectedGoal;

        [ObservableProperty] private string newMilestoneTitle = string.Empty;
        [ObservableProperty] private string newArtifactPath = string.Empty;
        [ObservableProperty] private string newDecisionTitle = string.Empty;
        [ObservableProperty] private string newDecisionRationale = string.Empty;
        [ObservableProperty] private string newMemoryFact = string.Empty;
        [ObservableProperty] private string newMemoryScope = "project_knowledge";
        [ObservableProperty] private bool proactiveEnabled = true;
        [ObservableProperty] private bool proactiveQuietHoursEnabled;
        [ObservableProperty] private int proactiveQuietStartHour = 22;
        [ObservableProperty] private int proactiveQuietEndHour = 7;
        [ObservableProperty] private string generatedPlanPreview = string.Empty;
        [ObservableProperty] private string statusMessage = string.Empty;

        public ObservableCollection<ProjectDto> Projects { get; } = new();
        public ObservableCollection<GoalDto> Goals { get; } = new();
        public ObservableCollection<ProactiveDigestItemDto> ProactiveItems { get; } = new();
        public int[] AutonomyLevels { get; } = new[] { 0, 1, 2, 3, 4 };
        public string[] MemoryScopes { get; } = new[]
        {
            "project_knowledge", "explicit_saved", "user_preference",
            "profile_context", "task_history", "working_context"
        };

        public GoalsProjectsViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
        }

        partial void OnSelectedProjectChanged(ProjectDto? value)
        {
            if (value != null)
            {
                SelectedAutonomyLevel = value.AutonomyLevel;
                _ = LoadProjectDetailAsync(value.ProjectId);
            }
            else
            {
                SelectedProjectDetail = null;
            }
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
            var pSettings = await _ipcClient.GetProactiveSettingsAsync();
            var digest = await _ipcClient.GetProactiveDigestAsync();
            UiThread.Run(() =>
            {
                if (pSettings != null)
                {
                    ProactiveEnabled = pSettings.Enabled;
                    ProactiveQuietHoursEnabled = pSettings.QuietHoursEnabled;
                    ProactiveQuietStartHour = pSettings.QuietStartHour;
                    ProactiveQuietEndHour = pSettings.QuietEndHour;
                }
                var prevPid = SelectedProject?.ProjectId;
                Projects.Clear();
                foreach (var p in projects) Projects.Add(p);
                SelectedProject = prevPid != null
                    ? Projects.FirstOrDefault(p => p.ProjectId == prevPid) ?? Projects.FirstOrDefault()
                    : Projects.FirstOrDefault();

                Goals.Clear();
                foreach (var g in goals) Goals.Add(g);
                SelectedGoal = SelectedGoal != null
                    ? Goals.FirstOrDefault(g => g.GoalId == SelectedGoal.GoalId) ?? Goals.FirstOrDefault()
                    : Goals.FirstOrDefault();

                ProactiveItems.Clear();
                if (digest != null && !digest.Disabled && !digest.SuppressedByQuietHours)
                {
                    foreach (var item in digest.Items) ProactiveItems.Add(item);
                }
            });
            if (SelectedProject != null)
            {
                await LoadProjectDetailAsync(SelectedProject.ProjectId);
            }
        }

        private async Task LoadProjectDetailAsync(string projectId)
        {
            if (!_ipcClient.IsConnected || string.IsNullOrWhiteSpace(projectId)) return;
            var detail = await _ipcClient.GetProjectDetailAsync(projectId);
            UiThread.Run(() => SelectedProjectDetail = detail);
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
        public async Task SetProjectLifecycleAsync(string action)
        {
            if (SelectedProject == null || string.IsNullOrWhiteSpace(action)) return;
            var ok = await _ipcClient.SetProjectLifecycleAsync(SelectedProject.ProjectId, action);
            StatusMessage = ok
                ? $"Project '{SelectedProject.Name}' updated ({action})."
                : $"Failed updating project status ({action}).";
            await RefreshAllAsync();
        }

        [RelayCommand]
        public async Task ApplyAutonomyLevelAsync()
        {
            if (SelectedProject == null) return;
            var updated = await _ipcClient.UpdateProjectAutonomyAsync(SelectedProject.ProjectId, SelectedAutonomyLevel);
            StatusMessage = updated != null
                ? $"Autonomy set to Level {updated.AutonomyLevel} for '{updated.Name}'."
                : "Could not update project autonomy level.";
            await RefreshAllAsync();
        }

        [RelayCommand]
        public async Task PlanSelectedProjectAsync()
        {
            if (SelectedProject == null) return;
            var draft = await _ipcClient.PlanProjectAsync(SelectedProject.ProjectId, true);
            if (draft != null)
            {
                var missingNote = draft.MissingInformation.Count > 0
                    ? $" · Missing: {string.Join("; ", draft.MissingInformation)}"
                    : string.Empty;
                StatusMessage = $"Planned {draft.ParallelGroups.Count} DAG layer(s) ({draft.ComplexityEstimate}){missingNote}";
                await LoadProjectDetailAsync(SelectedProject.ProjectId);
            }
        }

        [RelayCommand]
        public async Task ReconcileSelectedProjectAsync()
        {
            if (SelectedProject == null) return;
            var ok = await _ipcClient.ReconcileProjectAsync(SelectedProject.ProjectId);
            StatusMessage = ok
                ? $"Reconciled project '{SelectedProject.Name}' against durable workflow state."
                : "Project reconciliation failed.";
            await LoadProjectDetailAsync(SelectedProject.ProjectId);
        }

        [RelayCommand]
        public async Task AttachArtifactAsync()
        {
            if (SelectedProject == null || string.IsNullOrWhiteSpace(NewArtifactPath)) return;
            var art = await _ipcClient.AttachProjectArtifactAsync(SelectedProject.ProjectId, NewArtifactPath.Trim());
            if (art != null)
            {
                StatusMessage = $"Attached artifact ({art.ValidityLabel}).";
                NewArtifactPath = string.Empty;
                await LoadProjectDetailAsync(SelectedProject.ProjectId);
            }
        }

        [RelayCommand]
        public void OpenArtifact(ProjectArtifactDto? artifact)
        {
            if (artifact == null || string.IsNullOrWhiteSpace(artifact.Path) || !File.Exists(artifact.Path))
            {
                StatusMessage = "Artifact file does not exist on disk.";
                return;
            }
            try
            {
                Process.Start(new ProcessStartInfo { FileName = artifact.Path, UseShellExecute = true });
            }
            catch (Exception ex)
            {
                StatusMessage = $"Unable to open artifact: {ex.Message}";
            }
        }

        [RelayCommand]
        public async Task AddDecisionAsync()
        {
            if (SelectedProject == null || string.IsNullOrWhiteSpace(NewDecisionTitle)) return;
            var dec = await _ipcClient.AddProjectDecisionAsync(SelectedProject.ProjectId, NewDecisionTitle.Trim(), NewDecisionRationale.Trim());
            if (dec != null)
            {
                StatusMessage = $"Recorded decision '{dec.Title}'.";
                NewDecisionTitle = string.Empty;
                NewDecisionRationale = string.Empty;
                await LoadProjectDetailAsync(SelectedProject.ProjectId);
            }
        }

        [RelayCommand]
        public async Task ExecuteTaskAsync(ProjectTaskDto? task)
        {
            if (SelectedProject == null || task == null) return;
            var status = await _ipcClient.ExecuteProjectTaskAsync(SelectedProject.ProjectId, task.TaskId);
            StatusMessage = $"Task '{task.Title}': {status ?? "unknown"}";
            await LoadProjectDetailAsync(SelectedProject.ProjectId);
        }

        [RelayCommand]
        public async Task ApproveTaskAsync(ProjectTaskDto? task)
        {
            if (SelectedProject == null || task == null) return;
            var ok = await _ipcClient.ApproveProjectTaskAsync(SelectedProject.ProjectId, task.TaskId);
            StatusMessage = ok
                ? $"Approved '{task.Title}' (bound to current tool arguments)."
                : $"Could not approve '{task.Title}'.";
            await LoadProjectDetailAsync(SelectedProject.ProjectId);
        }

        [RelayCommand]
        public async Task RejectTaskAsync(ProjectTaskDto? task)
        {
            if (SelectedProject == null || task == null) return;
            var ok = await _ipcClient.RejectProjectTaskAsync(SelectedProject.ProjectId, task.TaskId, "Rejected by user in Goals & Projects workspace.");
            StatusMessage = ok
                ? $"Rejected '{task.Title}'."
                : $"Could not reject '{task.Title}'.";
            await LoadProjectDetailAsync(SelectedProject.ProjectId);
        }

        [RelayCommand]
        public async Task RetryTaskAsync(ProjectTaskDto? task)
        {
            if (SelectedProject == null || task == null) return;
            var status = await _ipcClient.RetryProjectTaskAsync(SelectedProject.ProjectId, task.TaskId);
            StatusMessage = $"Retry '{task.Title}': {status ?? "unknown"}";
            await LoadProjectDetailAsync(SelectedProject.ProjectId);
        }

        [RelayCommand]
        public async Task VerifyTaskAsync(ProjectTaskDto? task)
        {
            if (SelectedProject == null || task == null) return;
            var ok = await _ipcClient.VerifyProjectTaskAsync(SelectedProject.ProjectId, task.TaskId);
            StatusMessage = ok
                ? $"Task '{task.Title}' passed verification check."
                : $"Task '{task.Title}' did not satisfy verification criteria yet.";
            await LoadProjectDetailAsync(SelectedProject.ProjectId);
        }

        [RelayCommand]
        public async Task CancelTaskAsync(ProjectTaskDto? task)
        {
            if (SelectedProject == null || task == null) return;
            var ok = await _ipcClient.CancelProjectTaskAsync(SelectedProject.ProjectId, task.TaskId);
            StatusMessage = ok ? $"Cancelled '{task.Title}'." : $"Failed cancelling '{task.Title}'.";
            await LoadProjectDetailAsync(SelectedProject.ProjectId);
        }

        [RelayCommand]
        public async Task AddMemoryAsync()
        {
            if (SelectedProject == null || string.IsNullOrWhiteSpace(NewMemoryFact)) return;
            var ok = await _ipcClient.AddProjectMemoryAsync(SelectedProject.ProjectId, NewMemoryFact.Trim(), NewMemoryScope);
            StatusMessage = ok ? "Saved scoped project memory." : "Rejected memory entry (raw media/secrets blocked).";
            if (ok) NewMemoryFact = string.Empty;
            await LoadProjectDetailAsync(SelectedProject.ProjectId);
        }

        [RelayCommand]
        public async Task DeleteMemoryAsync(ScopedMemoryDto? memory)
        {
            if (SelectedProject == null || memory == null) return;
            var ok = await _ipcClient.DeleteProjectMemoryAsync(SelectedProject.ProjectId, memory.Id);
            StatusMessage = ok ? "Deleted scoped memory." : "Failed deleting memory.";
            await LoadProjectDetailAsync(SelectedProject.ProjectId);
        }

        [RelayCommand]
        public async Task SaveProactiveSettingsAsync()
        {
            var dto = new ProactiveSettingsDto
            {
                Enabled = ProactiveEnabled,
                QuietHoursEnabled = ProactiveQuietHoursEnabled,
                QuietStartHour = ProactiveQuietStartHour,
                QuietEndHour = ProactiveQuietEndHour,
            };
            var ok = await _ipcClient.UpdateProactiveSettingsAsync(dto);
            StatusMessage = ok ? "Saved proactive assistance settings." : "Failed saving proactive settings.";
            await RefreshAllAsync();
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
