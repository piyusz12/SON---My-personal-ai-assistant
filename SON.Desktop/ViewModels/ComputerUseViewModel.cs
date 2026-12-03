// SON.Desktop/ViewModels/ComputerUseViewModel.cs — Windows Applications, UIA Inspection & Bounded Observation
using System;
using System.Collections.ObjectModel;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Media.Imaging;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    public partial class ComputerUseViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;

        [ObservableProperty] private VisibleWindowDto? selectedWindow;
        [ObservableProperty] private WindowUiElementDto? selectedUiElement;
        [ObservableProperty] private WindowInspectionReportDto? inspectionReport;
        [ObservableProperty] private BitmapSource? boundedCapturePreview;
        [ObservableProperty] private string? lastCapturePath;
        [ObservableProperty] private bool isBusy = false;
        [ObservableProperty] private string statusBanner = "Computer Use ready. Click Probe Windows or Inspect Window on demand.";

        public ObservableCollection<AppCapabilityDto> DetectedApplications { get; } = new();
        public ObservableCollection<VisibleWindowDto> VisibleWindows { get; } = new();
        public ObservableCollection<WindowUiElementDto> InspectedElements { get; } = new();

        public ComputerUseViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
        }

        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = RefreshStatusAsync();
        }

        public override void OnNavigatedFrom()
        {
            base.OnNavigatedFrom();
            ClearBoundedPreview();
        }

        [RelayCommand]
        public async Task RefreshStatusAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                StatusBanner = "Backend offline — Windows application & UIA probe unavailable.";
                return;
            }

            IsBusy = true;
            try
            {
                var status = await _ipcClient.GetComputerUseStatusAsync();
                if (status == null)
                {
                    StatusBanner = "Unable to retrieve Computer Use status.";
                    return;
                }

                RunOnUi(() =>
                {
                    string? prevTitle = SelectedWindow?.Title;
                    DetectedApplications.Clear();
                    foreach (var app in status.Applications) DetectedApplications.Add(app);

                    VisibleWindows.Clear();
                    foreach (var w in status.Windows) VisibleWindows.Add(w);

                    SelectedWindow = !string.IsNullOrEmpty(prevTitle)
                        ? VisibleWindows.FirstOrDefault(w => w.Title == prevTitle) ?? VisibleWindows.FirstOrDefault()
                        : VisibleWindows.FirstOrDefault();

                    StatusBanner = $"Detected {DetectedApplications.Count(a => a.Installed)} supported app(s) and {VisibleWindows.Count} active window(s). High-risk input actions remain approval-gated.";
                });
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task InspectWindowAsync(VisibleWindowDto? window)
        {
            var target = window ?? SelectedWindow;
            if (target == null || !_ipcClient.IsConnected || string.IsNullOrWhiteSpace(target.Title)) return;

            IsBusy = true;
            try
            {
                var report = await _ipcClient.InspectWindowAsync(target.Title);
                if (report != null)
                {
                    RunOnUi(() =>
                    {
                        InspectionReport = report;
                        InspectedElements.Clear();
                        foreach (var el in report.UiElements) InspectedElements.Add(el);
                        SelectedUiElement = InspectedElements.FirstOrDefault();
                        StatusBanner = $"UIA inspection: {report.SummaryText}";
                    });
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public async Task CaptureWindowOnceAsync(VisibleWindowDto? window)
        {
            var target = window ?? SelectedWindow;
            if (target == null || !_ipcClient.IsConnected || string.IsNullOrWhiteSpace(target.Title)) return;

            IsBusy = true;
            try
            {
                var capture = await _ipcClient.CaptureWindowAsync(target.Title);
                if (capture != null && !string.IsNullOrEmpty(capture.ImagePath))
                {
                    RunOnUi(() =>
                    {
                        LastCapturePath = capture.ImagePath;
                        LoadBoundedPreview(capture.ImagePath);
                        StatusBanner = $"On-demand capture complete: {capture.Window.Title} ({capture.ByteCount} bytes).";
                    });
                }
            }
            finally
            {
                IsBusy = false;
            }
        }

        [RelayCommand]
        public void ClearBoundedPreview()
        {
            BoundedCapturePreview = null;
        }

        private void LoadBoundedPreview(string path)
        {
            try
            {
                if (!File.Exists(path)) return;
                var bmp = new BitmapImage();
                bmp.BeginInit();
                bmp.CacheOption = BitmapCacheOption.OnLoad;
                bmp.DecodePixelWidth = 760; // Bounded memory decode for observation preview
                bmp.UriSource = new Uri(path, UriKind.Absolute);
                bmp.EndInit();
                bmp.Freeze();
                BoundedCapturePreview = bmp;
            }
            catch
            {
                BoundedCapturePreview = null;
            }
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
