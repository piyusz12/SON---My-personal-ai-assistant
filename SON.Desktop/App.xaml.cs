// SON.Desktop/App.xaml.cs — Application Entry Point and DI Container Setup
//
// Architectural role in SON.Desktop:
//   - Bootstraps the WPF application, directory layout (SonPaths), crash logging, and software-rendering fallback.
//   - Configures the Microsoft.Extensions.DependencyInjection container for all Services, ViewModels, and top-level Windows.
//   - Initializes the system tray (TrayService), wires global tray automation controls to IPC, and launches MainWindow
//     (or starts minimized in the tray when launched with --tray) before kicking off MainWindowViewModel.InitializeAsync().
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
    /// <summary>
    /// WPF application entry point responsible for service registration, crash diagnostics,
    /// tray-aware lifetime management, and startup orchestration.
    /// </summary>
    public partial class App : Application
    {
        private IServiceProvider? _serviceProvider;

        private static string LogsDirectory => SonPaths.LogsDirectory;

        /// <summary>
        /// Appends a timestamped lifecycle milestone to <c>app_lifecycle.log</c> without throwing on I/O failure.
        /// </summary>
        private static void SafeLogLifecycle(string message)
        {
            try
            {
                Directory.CreateDirectory(LogsDirectory);
                File.AppendAllText(Path.Combine(LogsDirectory, "app_lifecycle.log"), $"[{DateTime.Now}] {message}\n");
            }
            catch { }
        }

        /// <summary>
        /// Writes unhandled exception diagnostics to a crash file inside the SON logs directory.
        /// </summary>
        private static void SafeWriteCrash(string filename, string content)
        {
            try
            {
                Directory.CreateDirectory(LogsDirectory);
                File.WriteAllText(Path.Combine(LogsDirectory, filename), $"[{DateTime.Now}]\n{content}\n");
            }
            catch { }
        }

        /// <summary>
        /// Exposes the root DI service provider for views or helpers that cannot use constructor injection.
        /// </summary>
        public static IServiceProvider Services { get; private set; } = null!;

        /// <summary>
        /// Initializes logging, GPU/software rendering fallback, DI services, theme preferences,
        /// system tray integration, and the main window.
        /// </summary>
        protected override void OnStartup(StartupEventArgs e)
        {
            base.OnStartup(e);
            SonPaths.EnsureLayout();

            // Keep the process alive in the tray when MainWindow is hidden; shutdown is triggered explicitly.
            this.ShutdownMode = ShutdownMode.OnExplicitShutdown;
            SafeLogLifecycle("OnStartup started");

            // Fall back to software rendering on Tier-0 graphics adapters to prevent blank WPF surfaces.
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
                // Recover from UCEERR_RENDERTHREADFAILURE (0x88980406) by switching to software rendering.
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
            var identityVm = _serviceProvider.GetRequiredService<AssistantIdentityViewModel>();
            var onboardingVm = _serviceProvider.GetRequiredService<OnboardingViewModel>();
            var privacyVm = _serviceProvider.GetRequiredService<PrivacyPermissionsViewModel>();
            var providersVm = _serviceProvider.GetRequiredService<ProvidersViewModel>();
            var chatVm = _serviceProvider.GetRequiredService<ChatViewModel>();
            var homeVm = _serviceProvider.GetRequiredService<HomeViewModel>();

            void SyncShellForProfile(Models.ProfileRecordDto rec, bool switchProfileScope)
            {
                mainVm.ApplyProfileRecord(rec);
                if (switchProfileScope)
                {
                    chatVm.SwitchProfileScope(rec.ProfileId, rec.Identity?.Name);
                    _ = chatVm.SyncBackendConversationsAsync();
                }
                chatVm.SyncAssistantIdentity(rec.Identity?.Name, rec.Identity?.Avatar, rec.OperatingMode);
                homeVm.SyncProfileIdentity(rec);
                _ = mainVm.RefreshProfileSelectorAsync();
            }

            mainVm.ActiveProfileApplied += (_, rec) =>
            {
                chatVm.SyncAssistantIdentity(rec.Identity?.Name, rec.Identity?.Avatar, rec.OperatingMode);
                homeVm.SyncProfileIdentity(rec);
            };
            identityVm.ActiveProfileChanged += (_, rec) => SyncShellForProfile(rec, switchProfileScope: true);
            onboardingVm.OnboardingFinished += (_, rec) => SyncShellForProfile(rec, switchProfileScope: true);
            privacyVm.PrivacyUpdated += (_, rec) => SyncShellForProfile(rec, switchProfileScope: false);
            providersVm.ExecutionModeChanged += (_, rec) => SyncShellForProfile(rec, switchProfileScope: false);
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

            // Start backend initialization and IPC connection asynchronously once the UI is ready.
            SafeLogLifecycle("MainWindow shown successfully");
            string? visualQaDir = Array.Find(e.Args, a => a.StartsWith("--visual-qa-dir=", StringComparison.OrdinalIgnoreCase))
                ?.Split('=', 2)[1];
            string? overlayVerifyDir = Array.Find(e.Args, a => a.StartsWith("--verify-overlay-dir=", StringComparison.OrdinalIgnoreCase))
                ?.Split('=', 2)[1];
            string? v831VerifyDir = Array.Find(e.Args, a => a.StartsWith("--verify-v831-dir=", StringComparison.OrdinalIgnoreCase))
                ?.Split('=', 2)[1];
            if (!string.IsNullOrWhiteSpace(v831VerifyDir))
            {
                _ = RunV831InteractiveVerifyAsync(
                    mainWindow,
                    mainVm,
                    _serviceProvider.GetRequiredService<LiveComputerViewModel>(),
                    _serviceProvider.GetRequiredService<IThemeService>(),
                    ipc,
                    v831VerifyDir);
            }
            else if (!string.IsNullOrWhiteSpace(overlayVerifyDir))
            {
                _ = RunOverlayVerificationAsync(mainWindow, mainVm, overlayVerifyDir);
            }
            else if (!string.IsNullOrWhiteSpace(visualQaDir))
            {
                _ = RunVisualQaCaptureAsync(mainWindow, mainVm, _serviceProvider.GetRequiredService<IThemeService>(), visualQaDir);
            }
            else if (startInTray)
            {
                _ = System.Threading.Tasks.Task.Run(async () =>
                {
                    await mainVm.InitializeAsync();
                    if (ipc.IsConnected)
                    {
                        await ipc.SetRuntimePostureAsync("ui_closed_tray_resident_background_active");
                    }
                });
            }
            else
            {
                _ = mainVm.InitializeAsync();
            }
        }

        private static IntPtr GetForegroundWindow() => SON.Desktop.Services.NativeWindowMethods.GetForegroundWindow();
        private static IntPtr WindowFromPoint(SON.Desktop.Services.NativeWindowMethods.NativePoint pt) => SON.Desktop.Services.NativeWindowMethods.WindowFromPoint(pt);
        private static IntPtr GetWindowLongPtr64(IntPtr hWnd, int nIndex) => SON.Desktop.Services.NativeWindowMethods.GetWindowLongPtr64(hWnd, nIndex);
        private static bool GetWindowRect(IntPtr hWnd, out SON.Desktop.Services.NativeWindowMethods.NativeRect rect) => SON.Desktop.Services.NativeWindowMethods.GetWindowRect(hWnd, out rect);
        private static uint GetDpiForWindow(IntPtr hWnd) => SON.Desktop.Services.NativeWindowMethods.GetDpiForWindow(hWnd);

        private async System.Threading.Tasks.Task RunV831InteractiveVerifyAsync(
            MainWindow mainWindow,
            MainWindowViewModel mainVm,
            LiveComputerViewModel liveVm,
            IThemeService themeSvc,
            IIpcClient ipc,
            string outDir)
        {
            var results = new System.Collections.Generic.Dictionary<string, object?>();
            try
            {
                Directory.CreateDirectory(outDir);
                string url = Environment.GetEnvironmentVariable("SON_V831_URL") ?? string.Empty;
                string destFolder = Environment.GetEnvironmentVariable("SON_V831_OUT_FOLDER") ?? Path.Combine(outDir, "artifact_out");
                Directory.CreateDirectory(destFolder);

                mainWindow.Width = 1366;
                mainWindow.Height = 900;
                themeSvc.SetTheme("Obsidian Dark");
                await mainVm.InitializeAsync();
                mainVm.Navigate(NavigationPage.LiveComputer);
                await liveVm.LoadAsync();
                await System.Threading.Tasks.Task.Delay(400);
                results["ipc_connected"] = ipc.IsConnected;

                // 1. Start Live Session
                await liveVm.StartSessionCommand.ExecuteAsync(null);
                await System.Threading.Tasks.Task.Delay(400);
                results["session_started"] = !string.IsNullOrWhiteSpace(liveVm.SessionId) && liveVm.SessionId != "None";
                await CaptureSingleWindowPngAsync(mainWindow, Path.Combine(outDir, "wpf_01_live_session_dark.png"));

                // 2. Create CDP browser session & navigate via real `browser.navigate` IPC
                liveVm.BrowserUrl = url;
                await liveVm.NavigateBrowserCommand.ExecuteAsync(null);
                await System.Threading.Tasks.Task.Delay(400);
                results["browser_session_id"] = liveVm.ActiveBrowserSessionId;
                results["browser_final_url"] = liveVm.ActiveBrowserUrl;
                results["browser_status"] = liveVm.BrowserStatusText;
                await CaptureSingleWindowPngAsync(mainWindow, Path.Combine(outDir, "wpf_02_browser_navigated_dark.png"));

                // 3. Plan Workflow A (RequireBrowserCdp = true!) -> Reject test first
                liveVm.SelectedWorkflowKind = "browser_markdown";
                liveVm.OutputFolder = destFolder;
                liveVm.OutputFilename = "wpf_rejected.md";
                liveVm.WorkflowGoalText = "Extract the important facts, table, and links from the open browser page into a clean Markdown summary.";
                await liveVm.PlanWorkflowCommand.ExecuteAsync(null);
                await System.Threading.Tasks.Task.Delay(350);
                results["reject_plan_pending"] = liveVm.HasPendingApproval;
                results["reject_plan_source"] = liveVm.PendingPlanSource;
                await liveVm.RejectWorkflowCommand.ExecuteAsync(null);
                await System.Threading.Tasks.Task.Delay(250);
                results["reject_file_exists"] = File.Exists(Path.Combine(destFolder, "wpf_rejected.md"));

                // 4. Plan Workflow A -> Approval Gate screenshot -> Approve & Save -> Verified Artifact
                liveVm.OutputFilename = "wpf_browser_summary.md";
                await liveVm.PlanWorkflowCommand.ExecuteAsync(null);
                await System.Threading.Tasks.Task.Delay(400);
                bool fileBeforeApprove = File.Exists(Path.Combine(destFolder, "wpf_browser_summary.md"));
                results["plan_pending_approval"] = liveVm.HasPendingApproval;
                results["file_existed_before_approve"] = fileBeforeApprove;
                results["proposed_path"] = liveVm.PendingProposedPath;
                results["plan_source"] = liveVm.PendingPlanSource;
                await CaptureSingleWindowPngAsync(mainWindow, Path.Combine(outDir, "wpf_03_plan_approval_dark.png"));

                await liveVm.ApproveWorkflowCommand.ExecuteAsync(null);
                await System.Threading.Tasks.Task.Delay(400);
                string artPath = liveVm.VerifiedArtifactPath;
                results["has_verified_artifact"] = liveVm.HasVerifiedArtifact;
                results["artifact_path"] = artPath;
                results["artifact_exists"] = !string.IsNullOrWhiteSpace(artPath) && File.Exists(artPath);
                results["artifact_detail"] = liveVm.VerifiedArtifactDetail;
                results["open_file_dir_exists"] = !string.IsNullOrWhiteSpace(artPath) && Directory.Exists(Path.GetDirectoryName(artPath));
                await CaptureSingleWindowPngAsync(mainWindow, Path.Combine(outDir, "wpf_04_verified_artifact_dark.png"));

                // 5. Switch to Porcelain Light theme
                themeSvc.SetTheme("Porcelain Light");
                await System.Threading.Tasks.Task.Delay(400);
                await CaptureSingleWindowPngAsync(mainWindow, Path.Combine(outDir, "wpf_05_verified_artifact_light.png"));

                // 6. Trigger Kill Switch and verify browser/session stopped
                await liveVm.KillSwitchCommand.ExecuteAsync(null);
                await System.Threading.Tasks.Task.Delay(350);
                results["kill_switch_engaged"] = liveVm.IsKillSwitchEngaged;
                results["browser_cleared_after_kill"] = string.IsNullOrWhiteSpace(liveVm.ActiveBrowserSessionId);
                await CaptureSingleWindowPngAsync(mainWindow, Path.Combine(outDir, "wpf_06_kill_switch_light.png"));

                results["honest_method"] = "real_connected_wpf_window_invoking_bound_commands_on_isolated_debug_pipe";
                results["completed_ok"] = true;
            }
            catch (Exception ex)
            {
                results["completed_ok"] = false;
                results["error"] = ex.ToString();
            }
            finally
            {
                File.WriteAllText(
                    Path.Combine(outDir, "v831_wpf_interactive_report.json"),
                    System.Text.Json.JsonSerializer.Serialize(results, new System.Text.Json.JsonSerializerOptions { WriteIndented = true }));
                Shutdown(0);
            }
        }

        private async System.Threading.Tasks.Task RunOverlayVerificationAsync(
            MainWindow mainWindow,
            MainWindowViewModel mainVm,
            string outDir)
        {
            try
            {
                Directory.CreateDirectory(outDir);
                mainVm.Navigate(NavigationPage.LiveComputer);
                mainWindow.Activate();
                await System.Threading.Tasks.Task.Delay(600);
                mainWindow.UpdateLayout();

                var mainHwnd = new System.Windows.Interop.WindowInteropHelper(mainWindow).Handle;
                GetWindowRect(mainHwnd, out var rect);
                uint mainDpi = GetDpiForWindow(mainHwnd);
                var fgBefore = GetForegroundWindow();
                var dpi = VisualTreeHelper.GetDpi(mainWindow);

                var overlay = new LiveOverlayWindow();
                var hint = new Models.OverlayHintDto
                {
                    Active = true,
                    Label = "V7.1 Live Overlay Verification",
                    AppName = "SON.Desktop.exe",
                    StepText = "Click-through & DPI alignment check",
                    Opacity = 0.85,
                    TargetBounds = new Models.WindowBoundsDto
                    {
                        Left = rect.Left,
                        Top = rect.Top,
                        Right = rect.Right,
                        Bottom = rect.Bottom,
                    },
                };
                overlay.ApplyHint(enabled: true, opacity: 0.85, captureActive: true, sessionState: "observing", hint: hint);
                await System.Threading.Tasks.Task.Delay(500);
                overlay.UpdateLayout();

                var ovHwnd = new System.Windows.Interop.WindowInteropHelper(overlay).Handle;
                long exStyle = GetWindowLongPtr64(ovHwnd, -20).ToInt64();
                var fgAfter = GetForegroundWindow();
                var centerPt = new SON.Desktop.Services.NativeWindowMethods.NativePoint { X = (rect.Left + rect.Right) / 2, Y = (rect.Top + rect.Bottom) / 2 };
                var hitHwnd = WindowFromPoint(centerPt);

                // Save real desktop screenshot capturing both SON MainWindow (LiveComputerView) & LiveOverlayWindow
                int pw = Math.Max(1, (int)Math.Round(SystemParameters.VirtualScreenWidth * dpi.DpiScaleX));
                int ph = Math.Max(1, (int)Math.Round(SystemParameters.VirtualScreenHeight * dpi.DpiScaleY));
                using (var bmp = new System.Drawing.Bitmap(pw, ph))
                using (var g = System.Drawing.Graphics.FromImage(bmp))
                {
                    int ox = (int)Math.Round(SystemParameters.VirtualScreenLeft * dpi.DpiScaleX);
                    int oy = (int)Math.Round(SystemParameters.VirtualScreenTop * dpi.DpiScaleY);
                    g.CopyFromScreen(ox, oy, 0, 0, bmp.Size);
                    bmp.Save(Path.Combine(outDir, "v71_overlay_visible.png"), System.Drawing.Imaging.ImageFormat.Png);
                }

                // Also test instant hide
                overlay.ApplyHint(enabled: false, opacity: 0.0, captureActive: false, sessionState: "stopped", hint: null);
                await System.Threading.Tasks.Task.Delay(250);
                bool visibleAfterHide = overlay.IsVisible;

                using (var bmp = new System.Drawing.Bitmap(pw, ph))
                using (var g = System.Drawing.Graphics.FromImage(bmp))
                {
                    int ox = (int)Math.Round(SystemParameters.VirtualScreenLeft * dpi.DpiScaleX);
                    int oy = (int)Math.Round(SystemParameters.VirtualScreenTop * dpi.DpiScaleY);
                    g.CopyFromScreen(ox, oy, 0, 0, bmp.Size);
                    bmp.Save(Path.Combine(outDir, "v71_overlay_hidden.png"), System.Drawing.Imaging.ImageFormat.Png);
                }

                // Resize verification
                double origW = mainWindow.Width;
                double origH = mainWindow.Height;
                mainWindow.Width = 1100;
                mainWindow.Height = 720;
                await System.Threading.Tasks.Task.Delay(250);
                GetWindowRect(mainHwnd, out var resizedRect);
                mainWindow.Width = origW;
                mainWindow.Height = origH;

                var report = new
                {
                    dpi_scale_x = dpi.DpiScaleX,
                    dpi_scale_y = dpi.DpiScaleY,
                    window_dpi = mainDpi,
                    virtual_screen_dip = new { SystemParameters.VirtualScreenLeft, SystemParameters.VirtualScreenTop, SystemParameters.VirtualScreenWidth, SystemParameters.VirtualScreenHeight },
                    main_hwnd = mainHwnd.ToInt64(),
                    main_rect_px = new { rect.Left, rect.Top, rect.Right, rect.Bottom, width = rect.Right - rect.Left, height = rect.Bottom - rect.Top },
                    main_wpf_dip = new { mainWindow.ActualWidth, mainWindow.ActualHeight },
                    resized_rect_px = new { width = resizedRect.Right - resizedRect.Left, height = resizedRect.Bottom - resizedRect.Top },
                    overlay_hwnd = ovHwnd.ToInt64(),
                    ex_style_hex = $"0x{exStyle:X}",
                    ws_ex_transparent = (exStyle & 0x20) != 0,
                    ws_ex_layered = (exStyle & 0x80000) != 0,
                    ws_ex_noactivate = (exStyle & 0x08000000) != 0,
                    ws_ex_toolwindow = (exStyle & 0x80) != 0,
                    focus_preserved = fgBefore == fgAfter,
                    hit_hwnd = hitHwnd.ToInt64(),
                    click_through_passed = hitHwnd != ovHwnd && hitHwnd != IntPtr.Zero,
                    visible_after_hide = visibleAfterHide,
                };
                File.WriteAllText(Path.Combine(outDir, "v71_overlay_report.json"), System.Text.Json.JsonSerializer.Serialize(report, new System.Text.Json.JsonSerializerOptions { WriteIndented = true }));
                overlay.Close();
            }
            catch (Exception ex)
            {
                File.WriteAllText(Path.Combine(outDir, "v71_overlay_error.txt"), ex.ToString());
            }
            finally
            {
                Shutdown(0);
            }
        }

        private async System.Threading.Tasks.Task RunVisualQaCaptureAsync(
            MainWindow mainWindow,
            MainWindowViewModel mainVm,
            IThemeService themeSvc,
            string outDir)
        {
            string originalTheme = themeSvc.ThemePreference;
            bool originalCollapsed = mainVm.IsSidebarCollapsed;
            try
            {
                Directory.CreateDirectory(outDir);
                await System.Threading.Tasks.Task.WhenAny(
                    mainVm.InitializeAsync(),
                    System.Threading.Tasks.Task.Delay(6000));
                await System.Threading.Tasks.Task.Delay(500);

                NavigationPage[] pages =
                {
                    NavigationPage.Home,
                    NavigationPage.MyWork,
                    NavigationPage.GoalsProjects,
                    NavigationPage.Chat,
                    NavigationPage.LiveComputer,
                    NavigationPage.Voice,
                    NavigationPage.Memory,
                    NavigationPage.Workflows,
                    NavigationPage.Automation,
                    NavigationPage.BrowserSessions,
                    NavigationPage.ComputerUse,
                    NavigationPage.Providers,
                    NavigationPage.Connectors,
                    NavigationPage.Settings,
                    NavigationPage.SystemHealth,
                    NavigationPage.AssistantIdentity
                };

                // Pass 1 & 2: Expanded 236px sidebar across Dark & Light
                mainVm.IsSidebarCollapsed = false;
                await System.Threading.Tasks.Task.Delay(250);
                await CaptureThemePassAsync(mainWindow, mainVm, themeSvc, "Obsidian Dark", "dark", 1366, 840, pages, outDir);
                await CaptureThemePassAsync(mainWindow, mainVm, themeSvc, "Porcelain Light", "light", 1366, 840, pages, outDir);

                // Pass 3: Compact 1280x720 with collapsed 64px rail
                mainVm.IsSidebarCollapsed = true;
                await System.Threading.Tasks.Task.Delay(250);
                await CaptureThemePassAsync(mainWindow, mainVm, themeSvc, "Obsidian Dark", "compact1280", 1280, 720,
                    new[] { NavigationPage.Home, NavigationPage.Chat, NavigationPage.Settings }, outDir);

                // Pass 4: Transparent Apple Glass Mini Companion HUD (Dark Expanded, Dark Compact Pill, Light Expanded)
                var miniWin = _serviceProvider!.GetRequiredService<MiniCompanionWindow>();
                var miniVm = _serviceProvider!.GetRequiredService<MiniCompanionViewModel>();
                var workArea = SystemParameters.WorkArea;
                miniWin.Left = workArea.Right - miniWin.Width - 24;
                miniWin.Top = Math.Max(workArea.Top + 16, workArea.Bottom - 300);
                miniWin.Show();

                themeSvc.SetTheme("Obsidian Dark");
                miniVm.IsCompactGlassMode = false;
                await CaptureSingleWindowPngAsync(miniWin, Path.Combine(outDir, "dark_MiniCompanion.png"));
                miniVm.IsCompactGlassMode = true;
                await CaptureSingleWindowPngAsync(miniWin, Path.Combine(outDir, "dark_MiniCompanionCompact.png"));

                themeSvc.SetTheme("Porcelain Light");
                miniVm.IsCompactGlassMode = false;
                await CaptureSingleWindowPngAsync(miniWin, Path.Combine(outDir, "light_MiniCompanion.png"));
                miniWin.Hide();
            }
            catch (Exception ex)
            {
                SafeWriteCrash("visual_qa_error.log", ex.ToString());
            }
            finally
            {
                themeSvc.SetSidebarCollapsed(originalCollapsed);
                themeSvc.SetTheme(originalTheme);
                var backendMgr = _serviceProvider?.GetService<IBackendProcessManager>();
                if (backendMgr != null)
                {
                    await System.Threading.Tasks.Task.WhenAny(
                        backendMgr.StopBackendAsync(),
                        System.Threading.Tasks.Task.Delay(1500));
                }
                _serviceProvider?.GetService<TrayService>()?.Dispose();
                Environment.Exit(0);
            }
        }

        private static async System.Threading.Tasks.Task CaptureThemePassAsync(
            MainWindow mainWindow,
            MainWindowViewModel mainVm,
            IThemeService themeSvc,
            string themeName,
            string tag,
            double width,
            double height,
            NavigationPage[] pages,
            string outDir)
        {
            themeSvc.SetTheme(themeName);
            mainWindow.Width = width;
            mainWindow.Height = height;
            mainWindow.UpdateLayout();

            foreach (var page in pages)
            {
                mainVm.Navigate(page);
                await System.Threading.Tasks.Task.Delay(320);
                mainWindow.UpdateLayout();

                var dpi = VisualTreeHelper.GetDpi(mainWindow);
                int pw = Math.Max(1, (int)Math.Round(mainWindow.ActualWidth * dpi.DpiScaleX));
                int ph = Math.Max(1, (int)Math.Round(mainWindow.ActualHeight * dpi.DpiScaleY));
                var rtb = new System.Windows.Media.Imaging.RenderTargetBitmap(pw, ph, dpi.PixelsPerInchX, dpi.PixelsPerInchY, PixelFormats.Pbgra32);
                rtb.Render(mainWindow);

                var encoder = new System.Windows.Media.Imaging.PngBitmapEncoder();
                encoder.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(rtb));
                string path = Path.Combine(outDir, $"{tag}_{page}.png");
                using var fs = new FileStream(path, FileMode.Create, FileAccess.Write);
                encoder.Save(fs);
            }
        }

        private static async System.Threading.Tasks.Task CaptureSingleWindowPngAsync(Window window, string path)
        {
            await System.Threading.Tasks.Task.Delay(280);
            window.UpdateLayout();
            var dpi = VisualTreeHelper.GetDpi(window);
            int pw = Math.Max(1, (int)Math.Round(window.ActualWidth * dpi.DpiScaleX));
            int ph = Math.Max(1, (int)Math.Round(window.ActualHeight * dpi.DpiScaleY));
            var rtb = new System.Windows.Media.Imaging.RenderTargetBitmap(pw, ph, dpi.PixelsPerInchX, dpi.PixelsPerInchY, PixelFormats.Pbgra32);
            rtb.Render(window);
            var encoder = new System.Windows.Media.Imaging.PngBitmapEncoder();
            encoder.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(rtb));
            using var fs = new FileStream(path, FileMode.Create, FileAccess.Write);
            encoder.Save(fs);
        }

        /// <summary>
        /// Registers singleton infrastructure services, page ViewModels, the navigation factory, and shell windows.
        /// </summary>
        private static void ConfigureServices(IServiceCollection services)
        {
            // Core IPC, Theme, Notifications & Process Services
            services.AddSingleton<IIpcClient>(_ =>
            {
                var pipeOverride = Environment.GetEnvironmentVariable("SON_IPC_PIPE");
                var pipeName = string.IsNullOrWhiteSpace(pipeOverride) ? "son_desktop_ipc" : pipeOverride.Trim();
                var client = new NamedPipeIpcClient(pipeName);
                var tokOverride = Environment.GetEnvironmentVariable("SON_IPC_TOKEN");
                if (!string.IsNullOrWhiteSpace(tokOverride))
                {
                    client.AuthToken = tokOverride.Trim();
                }
                return client;
            });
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
            services.AddSingleton<MyWorkViewModel>();
            services.AddSingleton<GoalsProjectsViewModel>();
            services.AddSingleton<ChatViewModel>();
            services.AddSingleton<LiveComputerViewModel>();
            services.AddSingleton<VoiceViewModel>();
            services.AddSingleton<MemoryViewModel>();
            services.AddSingleton<OnboardingViewModel>();
            services.AddSingleton<AssistantIdentityViewModel>();
            services.AddSingleton<ProvidersViewModel>(sp =>
                new ProvidersViewModel(sp.GetRequiredService<IIpcClient>(), sp.GetRequiredService<INavigationService>()));
            services.AddSingleton<ConnectorsViewModel>();
            services.AddSingleton<PrivacyPermissionsViewModel>();
            services.AddSingleton<SkillsViewModel>();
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
                    NavigationPage.MyWork => sp.GetRequiredService<MyWorkViewModel>(),
                    NavigationPage.GoalsProjects => sp.GetRequiredService<GoalsProjectsViewModel>(),
                    NavigationPage.Chat => sp.GetRequiredService<ChatViewModel>(),
                    NavigationPage.LiveComputer => sp.GetRequiredService<LiveComputerViewModel>(),
                    NavigationPage.Voice => sp.GetRequiredService<VoiceViewModel>(),
                    NavigationPage.Memory => sp.GetRequiredService<MemoryViewModel>(),
                    NavigationPage.Onboarding => sp.GetRequiredService<OnboardingViewModel>(),
                    NavigationPage.AssistantIdentity => sp.GetRequiredService<AssistantIdentityViewModel>(),
                    NavigationPage.Providers => sp.GetRequiredService<ProvidersViewModel>(),
                    NavigationPage.Connectors => sp.GetRequiredService<ConnectorsViewModel>(),
                    NavigationPage.PrivacyPermissions => sp.GetRequiredService<PrivacyPermissionsViewModel>(),
                    NavigationPage.Skills => sp.GetRequiredService<SkillsViewModel>(),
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

        /// <summary>
        /// Disposes managed IPC, backend process, and tray resources during application shutdown.
        /// </summary>
        protected override void OnExit(ExitEventArgs e)
        {
            SafeLogLifecycle($"OnExit called with exit code {e.ApplicationExitCode}");
            if (_serviceProvider != null)
            {
                _serviceProvider.GetService<LiveComputerViewModel>()?.Dispose();
                _serviceProvider.GetService<IBackendProcessManager>()?.Dispose();
                _serviceProvider.GetService<IIpcClient>()?.Dispose();
                _serviceProvider.GetService<TrayService>()?.Dispose();
            }
            base.OnExit(e);
        }
    }
}
