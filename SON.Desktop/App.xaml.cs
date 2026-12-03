// SON.Desktop/App.xaml.cs — Application Entry Point and DI Container Setup
using System;
using System.IO;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using Microsoft.Extensions.DependencyInjection;
using SON.Desktop.Services;
using SON.Desktop.ViewModels;
using SON.Desktop.Views;

namespace SON.Desktop
{
    public partial class App : Application
    {
        private IServiceProvider? _serviceProvider;

        private static string LogsDirectory => SonPaths.LogsDirectory;

        private static void SafeLogLifecycle(string message)
        {
            try
            {
                Directory.CreateDirectory(LogsDirectory);
                File.AppendAllText(Path.Combine(LogsDirectory, "app_lifecycle.log"), $"[{DateTime.Now}] {message}\n");
            }
            catch { }
        }

        private static void SafeWriteCrash(string filename, string content)
        {
            try
            {
                Directory.CreateDirectory(LogsDirectory);
                File.WriteAllText(Path.Combine(LogsDirectory, filename), $"[{DateTime.Now}]\n{content}\n");
            }
            catch { }
        }

        public static IServiceProvider Services { get; private set; } = null!;

        protected override void OnStartup(StartupEventArgs e)
        {
            base.OnStartup(e);
            SonPaths.EnsureLayout();

            this.ShutdownMode = ShutdownMode.OnExplicitShutdown;
            SafeLogLifecycle("OnStartup started");

            try
            {
                if ((RenderCapability.Tier >> 16) == 0)
                {
                    RenderOptions.ProcessRenderMode = RenderMode.SoftwareOnly;
                }
            }
            catch { }

            AppDomain.CurrentDomain.UnhandledException += (_, args) =>
                SafeWriteCrash("crash.log", args.ExceptionObject?.ToString() ?? "Unknown AppDomain exception");

            this.DispatcherUnhandledException += (_, args) =>
            {
                SafeWriteCrash("crash_dispatcher.log", args.Exception?.ToString() ?? "Unknown Dispatcher exception");
                if (args.Exception is System.Runtime.InteropServices.COMException comEx && (uint)comEx.ErrorCode == 0x88980406)
                {
                    try
                    {
                        RenderOptions.ProcessRenderMode = RenderMode.SoftwareOnly;
                        args.Handled = true;
                    }
                    catch { }
                }
            };

            var services = new ServiceCollection();
            ConfigureServices(services);
            _serviceProvider = services.BuildServiceProvider();
            Services = _serviceProvider;

            // Apply persisted theme, font scale & reduced motion before showing UI
            _serviceProvider.GetRequiredService<IThemeService>().ApplySavedPreferences();

            var mainWindow = _serviceProvider.GetRequiredService<MainWindow>();
            var mainVm = _serviceProvider.GetRequiredService<MainWindowViewModel>();
            var tray = _serviceProvider.GetRequiredService<TrayService>();
            var ipc = _serviceProvider.GetRequiredService<IIpcClient>();
            tray.InitializeTray();
            mainWindow.AttachTrayService(tray);
            tray.PauseAllRequested += () => { _ = ipc.GlobalAutomationControlAsync("automation.pause_all"); };
            tray.ResumeAllRequested += () => { _ = ipc.GlobalAutomationControlAsync("automation.resume_all"); };
            tray.StopActiveRunsRequested += () => { _ = ipc.GlobalAutomationControlAsync("automation.stop_active"); };
            this.MainWindow = mainWindow;
            mainWindow.DataContext = mainVm;

            bool startInTray = Array.Exists(e.Args, a => string.Equals(a, "--tray", StringComparison.OrdinalIgnoreCase));
            try
            {
                if (!startInTray)
                {
                    mainWindow.Show();
                }
                else
                {
                    SafeLogLifecycle("Started minimized in system tray (--tray)");
                }
            }
            catch (System.Runtime.InteropServices.COMException comEx) when ((uint)comEx.ErrorCode == 0x88980406)
            {
                SafeLogLifecycle("Encountered UCEERR_RENDERTHREADFAILURE, falling back to SoftwareOnly render mode");
                RenderOptions.ProcessRenderMode = RenderMode.SoftwareOnly;
                mainWindow.Show();
            }

            SafeLogLifecycle("MainWindow shown successfully");
            _ = mainVm.InitializeAsync();
        }

        private static void ConfigureServices(IServiceCollection services)
        {
            // Core IPC, Theme, Notifications & Process Services
            services.AddSingleton<IIpcClient, NamedPipeIpcClient>();
            services.AddSingleton<IBackendProcessManager, BackendProcessManager>();
            services.AddSingleton<IScreenCaptureService, ScreenCaptureService>();
            services.AddSingleton<IThemeService, ThemeService>();
            services.AddSingleton<NotificationCenterService>();
            services.AddSingleton<ConfirmationService>();
            services.AddSingleton<IConfirmationService>(sp => sp.GetRequiredService<ConfirmationService>());
            services.AddSingleton<TrayService>();

            // ViewModels
            services.AddSingleton<MainWindowViewModel>();
            services.AddSingleton<HomeViewModel>();
            services.AddSingleton<ChatViewModel>();
            services.AddSingleton<VoiceViewModel>();
            services.AddSingleton<MemoryViewModel>();
            services.AddSingleton<WorkflowViewModel>();
            services.AddSingleton<ComputerUseViewModel>();
            services.AddSingleton<BrowserSessionsViewModel>();
            services.AddSingleton<AutomationViewModel>();
            services.AddSingleton<VisionViewModel>();
            services.AddSingleton<SystemHealthViewModel>();
            services.AddSingleton<ActivityAndAuditViewModel>();
            services.AddSingleton<SettingsViewModel>();
            services.AddSingleton<ModelsViewModel>();
            services.AddSingleton<SecurityViewModel>();
            services.AddSingleton<FilesViewModel>();
            services.AddSingleton<CodeViewModel>();
            services.AddSingleton<TasksViewModel>();
            services.AddSingleton<MiniCompanionViewModel>();

            // Navigation Service with ViewModel factory
            services.AddSingleton<INavigationService>(sp =>
            {
                return new NavigationService(page => page switch
                {
                    NavigationPage.Home => sp.GetRequiredService<HomeViewModel>(),
                    NavigationPage.Chat => sp.GetRequiredService<ChatViewModel>(),
                    NavigationPage.Voice => sp.GetRequiredService<VoiceViewModel>(),
                    NavigationPage.Memory => sp.GetRequiredService<MemoryViewModel>(),
                    NavigationPage.Workflows => sp.GetRequiredService<WorkflowViewModel>(),
                    NavigationPage.ComputerUse => sp.GetRequiredService<ComputerUseViewModel>(),
                    NavigationPage.BrowserSessions => sp.GetRequiredService<BrowserSessionsViewModel>(),
                    NavigationPage.Automation => sp.GetRequiredService<AutomationViewModel>(),
                    NavigationPage.Vision => sp.GetRequiredService<VisionViewModel>(),
                    NavigationPage.SystemHealth => sp.GetRequiredService<SystemHealthViewModel>(),
                    NavigationPage.ActivityAndAudit => sp.GetRequiredService<ActivityAndAuditViewModel>(),
                    NavigationPage.Settings => sp.GetRequiredService<SettingsViewModel>(),
                    NavigationPage.Models => sp.GetRequiredService<ModelsViewModel>(),
                    NavigationPage.Security => sp.GetRequiredService<SecurityViewModel>(),
                    NavigationPage.Files => sp.GetRequiredService<FilesViewModel>(),
                    NavigationPage.Code => sp.GetRequiredService<CodeViewModel>(),
                    NavigationPage.Tasks => sp.GetRequiredService<TasksViewModel>(),
                    _ => sp.GetRequiredService<HomeViewModel>(),
                });
            });

            // Views
            services.AddSingleton<MainWindow>();
            services.AddSingleton<MiniCompanionWindow>();
        }

        protected override void OnExit(ExitEventArgs e)
        {
            SafeLogLifecycle($"OnExit called with exit code {e.ApplicationExitCode}");
            if (_serviceProvider != null)
            {
                _serviceProvider.GetService<IBackendProcessManager>()?.Dispose();
                _serviceProvider.GetService<IIpcClient>()?.Dispose();
                _serviceProvider.GetService<TrayService>()?.Dispose();
            }
            base.OnExit(e);
        }
    }
}
