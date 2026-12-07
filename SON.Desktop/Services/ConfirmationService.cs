// SON.Desktop/Services/ConfirmationService.cs — Shared Destructive Action Confirmation Gate
//
// Architectural role in SON.Desktop:
//   - Provides an async, MVVM-bound modal confirmation dialog hosted inside MainWindow.
//   - ViewModels await ConfirmAsync(...) before executing destructive operations (deletions, resets, recovery, etc.);
//     Accept/Cancel RelayCommands resolve the underlying TaskCompletionSource<bool>.
using System;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Contract for requesting explicit user confirmation before executing sensitive or destructive actions.
    /// </summary>
    public interface IConfirmationService
    {
        bool IsOpen { get; }
        Task<bool> ConfirmAsync(string title, string message, string confirmText = "Confirm", bool isDanger = true);
    }

    /// <summary>
    /// Observable confirmation dialog state bridging ViewModels' <c>ConfirmAsync</c> calls to the shell overlay UI.
    /// </summary>
    public partial class ConfirmationService : ObservableObject, IConfirmationService
    {
        private TaskCompletionSource<bool>? _pendingTcs;

        [ObservableProperty]
        private bool isOpen;

        [ObservableProperty]
        private string title = "Confirm Action";

        [ObservableProperty]
        private string message = string.Empty;

        [ObservableProperty]
        private string confirmButtonText = "Confirm";

        [ObservableProperty]
        private bool isDangerousAction = true;

        /// <summary>
        /// Opens the confirmation modal and returns a task that resolves to <c>true</c> on Accept or <c>false</c> on Cancel.
        /// Cancels any previously pending prompt before opening the new one.
        /// </summary>
        public Task<bool> ConfirmAsync(string title, string message, string confirmText = "Confirm", bool isDanger = true)
        {
            _pendingTcs?.TrySetResult(false);
            Title = title;
            Message = message;
            ConfirmButtonText = confirmText;
            IsDangerousAction = isDanger;
            IsOpen = true;
            _pendingTcs = new TaskCompletionSource<bool>();
            return _pendingTcs.Task;
        }

        /// <summary>Confirms the pending action and closes the modal.</summary>
        [RelayCommand]
        public void Accept()
        {
            IsOpen = false;
            _pendingTcs?.TrySetResult(true);
            _pendingTcs = null;
        }

        /// <summary>Cancels the pending action and closes the modal.</summary>
        [RelayCommand]
        public void Cancel()
        {
            IsOpen = false;
            _pendingTcs?.TrySetResult(false);
            _pendingTcs = null;
        }
    }
}
