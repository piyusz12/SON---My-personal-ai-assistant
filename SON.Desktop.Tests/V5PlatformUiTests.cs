// SON.Desktop.Tests/V5PlatformUiTests.cs — Comprehensive V5.0 Frontend & Platform Tests
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using SON.Desktop.Models;
using SON.Desktop.Services;
using SON.Desktop.ViewModels;
using Xunit;

namespace SON.Desktop.Tests
{
    public class V5PlatformUiTests : IDisposable
    {
        private readonly string _tempRoot;

        public V5PlatformUiTests()
        {
            _tempRoot = Path.Combine(Path.GetTempPath(), $"son_v5_uitest_{Guid.NewGuid():N}");
            Directory.CreateDirectory(_tempRoot);
        }

        public void Dispose()
        {
            try
            {
                if (Directory.Exists(_tempRoot))
                    Directory.Delete(_tempRoot, recursive: true);
            }
            catch { }
        }

        [Fact]
        public async Task Test33_FirstRunOnboardingWizard_ConfiguresIdentityAndScrubsApiKeyFromMemory()
        {
            var mockIpc = new MockIpcClient();
            mockIpc.MockActiveProfile.Onboarding.Completed = false;
            var nav = new NavigationService(page => null!);
            var vm = new OnboardingViewModel(mockIpc, nav);

            await vm.LoadActiveProfileStateAsync();
            Assert.Equal(1, vm.CurrentStep);
            vm.NextStep();
            Assert.Equal(2, vm.CurrentStep);

            vm.OwnerDisplayName = "Alex";
            vm.AssistantName = "Friday";
            vm.AssistantAliasesCsv = "Fri";
            vm.SelectedPersonalityPreset = "friendly";
            vm.SelectedOperatingMode = "hybrid";
            vm.ProviderApiKey = "sk-should-be-wiped-from-vm";

            while (vm.CanGoNext) vm.NextStep();
            Assert.True(vm.IsStep8);

            await vm.CompleteOnboardingAsync();

            Assert.Equal(string.Empty, vm.ProviderApiKey);
            Assert.Equal("Friday", mockIpc.MockActiveProfile.Identity.Name);
            Assert.Equal("Alex", mockIpc.MockActiveProfile.OwnerDisplayName);
            Assert.True(mockIpc.MockActiveProfile.Onboarding.Completed);
            Assert.Equal(NavigationPage.Home, nav.CurrentPage);
        }

        [Fact]
        public async Task Test34_AssistantIdentityViewModel_CreatesSwitchesAndRenamesProfiles()
        {
            var mockIpc = new MockIpcClient();
            var vm = new AssistantIdentityViewModel(mockIpc);

            await vm.LoadProfilesAsync();
            Assert.Single(vm.Profiles);

            vm.NewAssistantName = "Nova";
            vm.NewOwnerName = "Taylor";
            await vm.CreateProfileAsync();

            Assert.Equal(2, vm.Profiles.Count);
            Assert.Equal("Nova", mockIpc.MockActiveProfile.Identity.Name);

            vm.AssistantName = "Nova Prime";
            vm.AliasesCsv = "Nvy";
            await vm.SaveIdentityAsync();
            Assert.Equal("Nova Prime", mockIpc.MockActiveProfile.Identity.Name);
        }

        [Fact]
        public async Task Test35_ProvidersViewModel_UpsertsProviderAndClearsSecretFromViewModel()
        {
            var mockIpc = new MockIpcClient();
            var vm = new ProvidersViewModel(mockIpc);

            vm.EditProviderId = "anthropic_cloud";
            vm.EditKind = "anthropic";
            vm.EditDisplayName = "Anthropic";
            vm.EditBaseUrl = "https://api.anthropic.com/v1";
            vm.EditDefaultModel = "claude-3-5-sonnet";
            vm.EditApiKey = "sk-ant-dpapi-only-123";
            await vm.SaveProviderAsync();

            Assert.Equal(string.Empty, vm.EditApiKey);
            var stored = mockIpc.MockProviders.First(p => p.ProviderId == "anthropic_cloud");
            Assert.True(stored.HasApiKey);
            Assert.False(stored.IsLocal);

            await vm.TestSelectedProviderAsync();
            Assert.Contains("ONLINE", vm.TestReportMessage);
        }

        [Fact]
        public async Task Test36_ConnectorsViewModel_OAuthPkceTokenAndDisconnect()
        {
            var mockIpc = new MockIpcClient();
            var vm = new ConnectorsViewModel(mockIpc);
            await vm.RefreshConnectorsAsync();

            vm.SelectedConnector = vm.Connectors.First(c => c.ConnectorId == "github");
            vm.ClientIdInput = "gh-client-v5";
            await vm.StartOAuthPkceAsync();
            Assert.Equal("mock_state_123", vm.PendingOauthState);

            vm.OauthCodeInput = "auth_code_999";
            await vm.CompleteOAuthCodeAsync();
            Assert.True(mockIpc.MockConnectors.First(c => c.ConnectorId == "github").Connected);

            await vm.DisconnectAsync();
            Assert.False(mockIpc.MockConnectors.First(c => c.ConnectorId == "github").Connected);
        }

        [Fact]
        public async Task Test37_ChatViewModel_AgentModeAndCloudPrivacyConfirmationGate()
        {
            var mockIpc = new MockIpcClient { SimulateCloudConfirmationOnce = true };
            string hist = Path.Combine(_tempRoot, "conv.json");
            var chatVm = new ChatViewModel(mockIpc, historyPath: hist)
            {
                SelectedAgentMode = "developer",
                InputText = "Refactor auth service"
            };

            await chatVm.UseStarterPromptAsync("Refactor auth service");
            Assert.Equal("developer", mockIpc.LastChatAgentMode);

            var replyMsg = chatVm.Messages.Last(m => m.IsAssistant);
            Assert.True(replyMsg.RequiresCloudConfirmation);

            await chatVm.ConfirmCloudSendCommand.ExecuteAsync(replyMsg);
            Assert.False(replyMsg.RequiresCloudConfirmation);
            Assert.Contains("Mock response for", replyMsg.Text);
        }

        [Fact]
        public async Task Test38_MemorySkillsAndPrivacy_ControlsOperateCleanly()
        {
            var mockIpc = new MockIpcClient();
            var memVm = new MemoryViewModel(mockIpc);
            await memVm.LoadFactsAsync();
            memVm.SelectedFact = memVm.Facts.FirstOrDefault();
            Assert.NotNull(memVm.SelectedFact);

            memVm.EditFactText = "Edited User Fact";
            await memVm.SaveEditedFactAsync();
            Assert.Equal("Edited User Fact", mockIpc.MockFacts.First().Fact);

            memVm.MemoryEnabled = false;
            await memVm.ToggleMemoryPersistenceAsync();
            Assert.False(mockIpc.MockActiveProfile.Privacy.MemoryEnabled);

            var skillVm = new SkillsViewModel(mockIpc);
            await skillVm.RefreshSkillsAsync();
            skillVm.NewSkillId = "release-checker";
            skillVm.NewSkillName = "Release Checker";
            await skillVm.InstallSkillAsync();
            Assert.Contains(mockIpc.MockSkills, s => s.SkillId == "release-checker");

            var privVm = new PrivacyPermissionsViewModel(mockIpc);
            privVm.SelectedOperatingMode = "hybrid";
            privVm.ConfirmBeforeCloud = true;
            await privVm.SavePrivacySettingsAsync();
            Assert.Equal("hybrid", mockIpc.MockActiveProfile.OperatingMode);
        }
    }
}
