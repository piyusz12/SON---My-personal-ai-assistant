// SON.Desktop/Services/IScreenCaptureService.cs — Unified Screen Capture Service Interface
//
// Architectural role in SON.Desktop:
//   - Abstracts primary-display capture for VisionViewModel and screenshot-based workflows.
using System.Windows.Media.Imaging;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Captures the desktop screen as an in-memory WPF <see cref="BitmapSource"/> or PNG file on disk.
    /// </summary>
    public interface IScreenCaptureService
    {
        BitmapSource? CapturePrimaryDisplay();
        string CaptureAndSaveDisplay(string? targetFilePath = null);
    }
}

