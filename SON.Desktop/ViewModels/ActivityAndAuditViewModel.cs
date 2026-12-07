// SON.Desktop/ViewModels/ActivityAndAuditViewModel.cs — Unified Notifications, Pending Approvals & Audit Trail
//
// Architectural role in SON.Desktop:
//   - Consolidates NotificationCenterService alerts (with category filtering), backend pending approvals
//     (`approvals_list` / `approval_resolve`), and recent security audit trail entries (`security_status`).
//   - Reconciles active backend approval IDs with the local notification drawer and provides deep-link navigation.
using System;
using System.Collections.ObjectModel;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// ViewModel for the Activity &amp; Audit workspace combining categorized alerts, approvals, and audit logs.
    /// </summary>
    public partial class ActivityAndAuditViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly NotificationCenterService _notificationCenter;
        private readonly INavigationService _navigationService;

        [ObservableProperty] private string selectedCategoryFilter = "All";
        [ObservableProperty] private string statusBanner = "Centralized notifications, approval gates, and audit history.";

        public NotificationCenterService NotificationCenter => _notificationCenter;
        public ObservableCollection<NotificationEntry> FilteredNotifications { get; } = new();
        public ObservableCollection<ApprovalItem> PendingApprovals { get; } = new();
        public ObservableCollection<string> RecentAuditEvents { get; } = new();

        public ObservableCollection<string> CategoryFilters { get; } = new()
        {
            "All",
            "Approval",
            "Workflow",
            "Routine",
            "Recovery",
            "Pressure",
            "Browser",
            "VoiceVision"
        };

        public ActivityAndAuditViewModel(
            IIpcClient ipcClient,
            NotificationCenterService notificationCenter,
            INavigationService navigationService)
        {
            _ipcClient = ipcClient;
            _notificationCenter = notificationCenter;
            _navigationService = navigationService;
            _notificationCenter.Notifications.CollectionChanged += (_, _) => RebuildNotificationFilter();
        }

        partial void OnSelectedCategoryFilterChanged(string value) => RebuildNotificationFilter();

        /// <summary>Rebuilds the category filter and fetches live approvals and audit logs on navigation.</summary>
        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            RebuildNotificationFilter();
            _ = RefreshAsync();
        }

        /// <summary>Fetches security status and pending approvals concurrently and reconciles notification state.</summary>
        [RelayCommand]
        public async Task RefreshAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                RunOnUi(() => StatusBanner = "Backend offline — displaying locally cached notifications only.");
                return;
            }

            try
            {
                var secTask = _ipcClient.GetSecurityStatusAsync();
                var approvalsTask = _ipcClient.GetPendingApprovalsAsync();
                await Task.WhenAll(secTask, approvalsTask);
                var sec = secTask.Result;
                var approvals = approvalsTask.Result;

                RunOnUi(() =>
                {
                    _notificationCenter.ReconcileActiveApprovals(approvals.Select(a => a.ApprovalId).ToList());
                    PendingApprovals.Clear();
                    foreach (var a in approvals)
                    {
                        PendingApprovals.Add(a);
                        _notificationCenter.Push(
                            $"approval_{a.ApprovalId}",
                            "Approval",
                            "Warning",
                            $"Approval Required: {a.ToolName}",
                            $"Risk: {a.RiskLevel} · Args: {a.ArgumentsSummary}",
                            isApprovalRequired: true,
                            targetPage: NavigationPage.ActivityAndAudit,
                            relatedId: a.ApprovalId);
                    }

                    RecentAuditEvents.Clear();
                    if (sec != null)
                    {
                        foreach (var evt in sec.RecentEvents)
                        {
                            string eventType = evt.TryGetValue("event_type", out var et) ? et?.ToString() ?? "EVENT" : "EVENT";
                            string status = evt.TryGetValue("status", out var st) ? st?.ToString() ?? "" : "";
                            string actor = evt.TryGetValue("actor", out var ac) ? ac?.ToString() ?? "" : "";
                            RecentAuditEvents.Add($"[{status}] {eventType} (actor: {actor})");
                        }
                    }

                    RebuildNotificationFilter();
                    StatusBanner = $"{PendingApprovals.Count} pending approval(s), {_notificationCenter.UnreadCount} unread alert(s), {RecentAuditEvents.Count} audit event(s).";
                });
            }
            catch (Exception ex)
            {
                RunOnUi(() => StatusBanner = $"Refresh error: {ex.Message}");
            }
        }

        private void RebuildNotificationFilter()
        {
            RunOnUi(() =>
            {
                FilteredNotifications.Clear();
                var matches = string.Equals(SelectedCategoryFilter, "All", StringComparison.OrdinalIgnoreCase)
                    ? _notificationCenter.Notifications
                    : _notificationCenter.Notifications.Where(n => string.Equals(n.Category, SelectedCategoryFilter, StringComparison.OrdinalIgnoreCase));
                foreach (var n in matches)
                {
                    FilteredNotifications.Add(n);
                }
            });
        }

        /// <summary>Approves an active tool approval request and refreshes the queue.</summary>
        [RelayCommand]
        public async Task ApproveItemAsync(ApprovalItem? item)
        {
            if (item == null || !_ipcClient.IsConnected) return;
            bool ok = await _ipcClient.ResolveApprovalAsync(item.ApprovalId, true);
            if (ok)
            {
                StatusBanner = $"Approved action {item.ToolName} ({item.ApprovalId}).";
                await RefreshAsync();
            }
        }

        /// <summary>Rejects an active tool approval request and refreshes the queue.</summary>
        [RelayCommand]
        public async Task DenyItemAsync(ApprovalItem? item)
        {
            if (item == null || !_ipcClient.IsConnected) return;
            bool ok = await _ipcClient.ResolveApprovalAsync(item.ApprovalId, false);
            if (ok)
            {
                StatusBanner = $"Rejected action {item.ToolName} ({item.ApprovalId}).";
                await RefreshAsync();
            }
        }

        [RelayCommand]
        public void MarkRead(NotificationEntry? entry)
        {
            if (entry != null) _notificationCenter.MarkAsRead(entry.Id);
        }

        [RelayCommand]
        public void ClearNotification(NotificationEntry? entry)
        {
            if (entry == null) return;
            bool cleared = _notificationCenter.ClearNotification(entry.Id);
            if (!cleared && entry.IsApprovalRequired)
            {
                StatusBanner = "Dismissing a notification never approves or removes an active approval request.";
            }
        }

        [RelayCommand]
        public void MarkAllRead() => _notificationCenter.MarkAllAsRead();

        [RelayCommand]
        public void ClearNonApproval() => _notificationCenter.ClearAllReadNonApproval();

        [RelayCommand]
        public void OpenSource(NotificationEntry? entry)
        {
            if (entry == null) return;
            _notificationCenter.MarkAsRead(entry.Id);
            if (entry.TargetPage.HasValue)
            {
                _navigationService.NavigateTo(entry.TargetPage.Value);
            }
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
