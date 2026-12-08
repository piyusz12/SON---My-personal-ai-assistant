// SON.Desktop/ViewModels/MyWorkViewModel.cs — Coworker Command Center, Approvals & Artifact Verifier ViewModel
using System.Collections.ObjectModel;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public partial class MyWorkViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;

        [ObservableProperty] private int overdueGoalsCount;
        [ObservableProperty] private int pendingApprovalsCount;
        [ObservableProperty] private int unavailableServicesCount;
        [ObservableProperty] private string runtimePostureLabel = "Desktop UI Active";
        [ObservableProperty] private string artifactPathInput = string.Empty;
        [ObservableProperty] private ArtifactVerificationDto? lastArtifactReport;
        [ObservableProperty] private string statusMessage = string.Empty;

        public ObservableCollection<ApprovalItem> PendingApprovals { get; } = new();
        public ObservableCollection<GoalDto> OverdueGoals { get; } = new();
        public ObservableCollection<RoutineRunDto> RecentRuns { get; } = new();

        public MyWorkViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = RefreshSummaryAsync();
        }

        [RelayCommand]
        public async Task RefreshSummaryAsync()
        {
            if (!_ipcClient.IsConnected) return;
            var summary = await _ipcClient.GetMonitoringSummaryAsync();
            if (summary == null) return;

            UiThread.Run(() =>
            {
                OverdueGoalsCount = summary.OverdueGoals.Count;
                PendingApprovalsCount = summary.PendingApprovalsCount;
                UnavailableServicesCount = summary.UnavailableServices.Count;

                PendingApprovals.Clear();
                foreach (var a in summary.PendingApprovals) PendingApprovals.Add(a);

                OverdueGoals.Clear();
                foreach (var g in summary.OverdueGoals) OverdueGoals.Add(g);

                RecentRuns.Clear();
                foreach (var r in summary.RecentRoutineRuns) RecentRuns.Add(r);

                StatusMessage = $"Monitoring updated · {PendingApprovalsCount} approval(s), {OverdueGoalsCount} overdue goal(s).";
            });
        }

        [RelayCommand]
        public async Task ApproveItemAsync(ApprovalItem? item)
        {
            if (item == null) return;
            if (await _ipcClient.ResolveApprovalAsync(item.ApprovalId, true))
            {
                StatusMessage = $"Approved '{item.ToolName}'.";
                await RefreshSummaryAsync();
            }
        }

        [RelayCommand]
        public async Task DenyItemAsync(ApprovalItem? item)
        {
            if (item == null) return;
            if (await _ipcClient.ResolveApprovalAsync(item.ApprovalId, false))
            {
                StatusMessage = $"Denied '{item.ToolName}'.";
                await RefreshSummaryAsync();
            }
        }

        [RelayCommand]
        public async Task VerifyArtifactAsync()
        {
            if (string.IsNullOrWhiteSpace(ArtifactPathInput)) return;
            var rep = await _ipcClient.VerifyArtifactAsync(ArtifactPathInput.Trim());
            LastArtifactReport = rep;
            StatusMessage = rep != null
                ? (rep.StructurallyValid ? $"Verified OK ({rep.ByteSize} bytes): {rep.Detail}" : $"Verification failed: {rep.Detail}")
                : "Artifact verification unavailable.";
        }
    }
}
