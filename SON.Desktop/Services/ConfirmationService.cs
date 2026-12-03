// SON.Desktop/Services/ConfirmationService.cs — Shared Destructive Action Confirmation Gate
using System;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;

namespace SON.Desktop.Services
{
    public interface IConfirmationService
    {
        bool IsOpen { get; }
        Task<bool> ConfirmAsync(string title, string message, string confirmText = "Confirm", bool isDanger = true);
    }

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

        [RelayCommand]
        public void Accept()
        {
            IsOpen = false;
            _pendingTcs?.TrySetResult(true);
            _pendingTcs = null;
        }

        [RelayCommand]
        public void Cancel()
        {
            IsOpen = false;
            _pendingTcs?.TrySetResult(false);
            _pendingTcs = null;
        }
    }
}
