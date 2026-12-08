// SON.Desktop.Tests/V6CoworkerUiTests.cs — V6.0 Coworker Workspaces, Goals, Side Chats, 3-Tier Connectors & Memory Tests
using System;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using SON.Desktop.Models;
using SON.Desktop.Services;
using SON.Desktop.ViewModels;
using SON.Desktop.Views;
using Xunit;

namespace SON.Desktop.Tests
{
    public class V6CoworkerUiTests
    {
        [Fact]
        public async Task Test55_GoalsProjectsViewModel_TracksProgressAndPlanBlueprints()
        {
            var mock = new MockIpcClient();
            var vm = new GoalsProjectsViewModel(mock);

            vm.NewProjectName = "SON V6 Launch";
            vm.NewProjectWorkspace = @"C:\AI\SON";
            vm.NewProjectDescription = "Ship coworker experience";
            await vm.CreateProjectCommand.ExecuteAsync(null);
            Assert.Single(vm.Projects);

            vm.NewGoalTitle = "Finish Desktop UX";
            vm.NewGoalDescription = "Add My Work and Goals workspaces";
            await vm.CreateGoalCommand.ExecuteAsync(null);
            Assert.Single(vm.Goals);

            vm.NewMilestoneTitle = "Build Views";
            await vm.AddMilestoneCommand.ExecuteAsync(null);
            vm.NewMilestoneTitle = "Run Tests";
            await vm.AddMilestoneCommand.ExecuteAsync(null);
            await vm.RefreshAllCommand.ExecuteAsync(null);
            Assert.Equal(2, vm.SelectedGoal!.Milestones.Count);

            await vm.CompleteMilestoneCommand.ExecuteAsync(vm.SelectedGoal.Milestones[0]);
            Assert.Equal(50.0, vm.SelectedGoal!.ProgressPercent);

            await vm.GeneratePlanBlueprintCommand.ExecuteAsync(null);
            Assert.Contains("Run Tests", vm.GeneratedPlanPreview);
        }

        [Fact]
        public async Task Test56_MyWorkViewModel_DisplaysMonitoringApprovalsAndVerifiesArtifacts()
        {
            var mock = new MockIpcClient();
            await mock.CreateGoalAsync("Overdue Demo", "Check summary");
            var vm = new MyWorkViewModel(mock);

            await vm.RefreshSummaryCommand.ExecuteAsync(null);
            Assert.Equal(1, vm.PendingApprovalsCount);
            Assert.Equal(1, vm.OverdueGoalsCount);

            vm.ArtifactPathInput = @"C:\AI\SON\dist\report.docx";
            await vm.VerifyArtifactCommand.ExecuteAsync(null);
            Assert.NotNull(vm.LastArtifactReport);
            Assert.True(vm.LastArtifactReport!.StructurallyValid);

            await vm.ApproveItemCommand.ExecuteAsync(vm.PendingApprovals[0]);
            Assert.Equal(1, mock.ResolveApprovalCalls);
        }

        [Fact]
        public async Task Test57_ConnectorsViewModel_SavesThreeTierScopedPermissions()
        {
            var mock = new MockIpcClient();
            mock.MockConnectors.Add(new ConnectorSummaryDto
            {
                ConnectorId = "gmail",
                Kind = "gmail",
                DisplayName = "Gmail",
                Connected = true,
                ReadOnly = true,
                PermissionTier = "read_only"
            });

            var vm = new ConnectorsViewModel(mock);
            await vm.RefreshConnectorsAsync();
            vm.SelectedConnector = vm.Connectors.First(c => c.ConnectorId == "gmail");
            vm.ReadOnlyMode = false;
            vm.SelectedPermissionTier = "allow_specific_actions";
            vm.AllowedOperationsCsv = "send_message";

            await vm.SaveConnectorPermissionsCommand.ExecuteAsync(null);
            var updated = mock.MockConnectors.First(c => c.ConnectorId == "gmail");
            Assert.Equal("allow_specific_actions", updated.PermissionTier);
            Assert.Contains("send_message", updated.AllowedOperations);
        }

        [Fact]
        public async Task Test58_MemoryViewModel_SupportsPinAndExcludeControls()
        {
            var mock = new MockIpcClient();
            var vm = new MemoryViewModel(mock);
            await vm.LoadFactsAsync();
            vm.SelectedFact = vm.Facts[0];

            await vm.PinSelectedFactCommand.ExecuteAsync(null);
            Assert.Contains("Pinned memory", vm.StatusMessage);

            await vm.ExcludeSelectedFactCommand.ExecuteAsync(null);
            Assert.Contains("Excluded memory", vm.StatusMessage);
        }

        [Fact]
        public void Test59_CoworkerViews_RenderCleanlyInObsidianAndPorcelainThemes()
        {
            V46UiTests.RunOnSta(() =>
            {
                V46UiTests.EnsureAppResourcesLoaded();
                var theme = new ThemeService(Path.Combine(Path.GetTempPath(), $"son_v6_theme_{Guid.NewGuid():N}.json"));
                foreach (var themeName in new[] { "Obsidian Dark", "Porcelain Light" })
                {
                    theme.SetTheme(themeName);
                    var myWork = new MyWorkView { DataContext = new MyWorkViewModel(new MockIpcClient()) };
                    var goals = new GoalsProjectsView { DataContext = new GoalsProjectsViewModel(new MockIpcClient()) };
                    myWork.Measure(new System.Windows.Size(1100, 800));
                    myWork.Arrange(new System.Windows.Rect(0, 0, 1100, 800));
                    goals.Measure(new System.Windows.Size(1100, 800));
                    goals.Arrange(new System.Windows.Rect(0, 0, 1100, 800));
                    Assert.True(myWork.ActualWidth > 0);
                    Assert.True(goals.ActualWidth > 0);
                }
            });
        }
    }
}
