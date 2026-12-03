// SON.Desktop/Services/INavigationService.cs — View Switching and Navigation Interface
using System;
using CommunityToolkit.Mvvm.ComponentModel;

namespace SON.Desktop.Services
{
    public enum NavigationPage
    {
        // Primary
        Home,
        Chat,
        Voice,
        Memory,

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

    public interface INavigationService
    {
        NavigationPage CurrentPage { get; }
        ObservableObject? CurrentViewModel { get; }

        event EventHandler<NavigationPage>? Navigated;

        void NavigateTo(NavigationPage page);
    }
}
