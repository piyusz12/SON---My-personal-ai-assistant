// SON.Desktop/Services/INavigationService.cs — View Switching and Navigation Interface
//
// Architectural role in SON.Desktop:
//   - Enumerates every navigable workspace page (`NavigationPage`) and defines the navigation service contract
//     consumed by MainWindowViewModel, command palette shortcuts, and notification deep-links.
using System;
using CommunityToolkit.Mvvm.ComponentModel;

namespace SON.Desktop.Services
{
    /// <summary>
    /// All top-level workspace routes supported by the SON Desktop shell.
    /// </summary>
    public enum NavigationPage
    {
        // Primary
        Home,
        MyWork,
        GoalsProjects,
        Chat,
        LiveComputer,
        Voice,
        Memory,

        // V5 Personalization & Platform Extensions
        Onboarding,
        AssistantIdentity,
        Providers,
        Connectors,
        Skills,
        PrivacyPermissions,

        // Automation
        Workflows,
        ComputerUse,
        BrowserSessions,
        Automation,

        // System
        Vision,
        SystemHealth,
        ActivityAndAudit,

        // Preferences
        Settings,
        Models,
        Security,

        // Legacy / Auxiliary Tools (Command Palette & Backwards Compatibility)
        Files,
        Code,
        Tasks,
    }

    /// <summary>
    /// Manages active page state and notifies shell observers when the user navigates between workspaces.
    /// </summary>
    public interface INavigationService
    {
        NavigationPage CurrentPage { get; }
        ObservableObject? CurrentViewModel { get; }

        event EventHandler<NavigationPage>? Navigated;

        void NavigateTo(NavigationPage page);
    }
}
