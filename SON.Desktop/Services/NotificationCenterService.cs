// SON.Desktop/Services/NotificationCenterService.cs — Bounded Centralized Notification & Approval State
//
// Architectural role in SON.Desktop:
//   - Maintains a capped (150-item) UI-thread-safe ObservableCollection of system, workflow, routine, and approval events.
//   - Enforces UI thread marshaling via UiThread.Run so background pollers (MainWindowViewModel, AutomationViewModel, etc.)
//     can safely push and reconcile approval alerts without cross-thread collection exceptions.
using System;
using System.Collections.ObjectModel;
using System.Linq;
using System.Windows;
using CommunityToolkit.Mvvm.ComponentModel;

namespace SON.Desktop.Services
{
    /// <summary>
    /// Represents a single entry in the notification drawer, optionally linked to an approval gate and target page.
    /// </summary>
    public partial class NotificationEntry : ObservableObject
    {
        public string Id { get; set; } = Guid.NewGuid().ToString("N");
        public string Category { get; set; } = "System"; // Workflow, Routine, Model, Recovery, Pressure, Approval, Browser, VoiceVision
        public string Severity { get; set; } = "Info";   // Info, Success, Warning, Error
        public string Title { get; set; } = string.Empty;
        public string Message { get; set; } = string.Empty;
        public string TimestampText { get; set; } = DateTime.Now.ToString("HH:mm:ss");
        public DateTimeOffset CreatedAtUtc { get; set; } = DateTimeOffset.UtcNow;
        public string? RelatedId { get; set; }
        public NavigationPage? TargetPage { get; set; }

        [ObservableProperty]
        private bool isRead;

        [ObservableProperty]
        private bool isApprovalRequired;

        public string IconKey => Severity switch
        {
            "Success" => "GeometryCheck",
            "Warning" => "GeometryWarning",
            "Error" => "GeometryError",
            _ => "GeometryInfo"
        };
    }

    /// <summary>
    /// Thread-safe, bounded store for desktop notifications and pending approval badge counts.
    /// </summary>
    public partial class NotificationCenterService : ObservableObject
    {
        private const int MaxNotifications = 150;

        public ObservableCollection<NotificationEntry> Notifications { get; } = new();

        [ObservableProperty]
        private int unreadCount;

        [ObservableProperty]
        private int pendingApprovalCount;

        /// <summary>
        /// Inserts or updates a notification by <paramref name="id"/> on the UI thread, capping history at 150 items.
        /// </summary>
        public void Push(
            string id,
            string category,
            string severity,
            string title,
            string message,
            bool isApprovalRequired = false,
            NavigationPage? targetPage = null,
            string? relatedId = null,
            string? timestampText = null)
        {
            RunOnUi(() =>
            {
                var existing = Notifications.FirstOrDefault(n => n.Id == id);
                if (existing != null)
                {
                    existing.IsApprovalRequired = isApprovalRequired;
                    existing.Severity = severity;
                    existing.Message = message;
                    RecalculateCounts();
                    return;
                }

                var entry = new NotificationEntry
                {
                    Id = id,
                    Category = category,
                    Severity = severity,
                    Title = title,
                    Message = message,
                    IsApprovalRequired = isApprovalRequired,
                    TargetPage = targetPage,
                    RelatedId = relatedId,
                    TimestampText = string.IsNullOrWhiteSpace(timestampText) ? DateTime.Now.ToString("HH:mm:ss") : timestampText,
                    IsRead = false,
                };

                Notifications.Insert(0, entry);
                while (Notifications.Count > MaxNotifications)
                {
                    Notifications.RemoveAt(Notifications.Count - 1);
                }
                RecalculateCounts();
            });
        }

        public void MarkAsRead(string? notificationId)
        {
            if (string.IsNullOrWhiteSpace(notificationId)) return;
            RunOnUi(() =>
            {
                var entry = Notifications.FirstOrDefault(n => n.Id == notificationId);
                if (entry != null)
                {
                    entry.IsRead = true;
                    RecalculateCounts();
                }
            });
        }

        public void MarkAllAsRead()
        {
            RunOnUi(() =>
            {
                foreach (var item in Notifications)
                {
                    item.IsRead = true;
                }
                RecalculateCounts();
            });
        }

        /// <summary>
        /// Clears a non-approval notification. Approval requests CANNOT be approved or dismissed away blindly;
        /// users must resolve them explicitly via Approve or Reject actions.
        /// </summary>
        public bool ClearNotification(string? notificationId)
        {
            if (string.IsNullOrWhiteSpace(notificationId)) return false;
            var entry = Notifications.FirstOrDefault(n => n.Id == notificationId);
            if (entry == null) return false;
            if (entry.IsApprovalRequired)
            {
                // Safety rule: dismissing a notification never approves or hides a pending approval gate.
                entry.IsRead = true;
                RecalculateCounts();
                return false;
            }

            RunOnUi(() =>
            {
                Notifications.Remove(entry);
                RecalculateCounts();
            });
            return true;
        }

        public void ClearAllReadNonApproval()
        {
            RunOnUi(() =>
            {
                for (int i = Notifications.Count - 1; i >= 0; i--)
                {
                    if (!Notifications[i].IsApprovalRequired)
                    {
                        Notifications.RemoveAt(i);
                    }
                }
                RecalculateCounts();
            });
        }

        /// <summary>
        /// Synchronizes the approval badge count with the backend's authoritative pending-approval count.
        /// </summary>
        public void SyncPendingApprovalsCount(int backendPendingApprovals)
        {
            RunOnUi(() =>
            {
                int localApprovals = Notifications.Count(n => n.IsApprovalRequired);
                PendingApprovalCount = Math.Max(backendPendingApprovals, localApprovals);
            });
        }

        /// <summary>
        /// Removes local approval notifications whose IDs are no longer active on the backend so resolved
        /// approvals disappear promptly from the drawer.
        /// </summary>
        public void ReconcileActiveApprovals(IReadOnlyCollection<string> activeApprovalIds)
        {
            RunOnUi(() =>
            {
                var activeSet = activeApprovalIds is HashSet<string> hs
                    ? hs
                    : new HashSet<string>(activeApprovalIds, StringComparer.Ordinal);
                bool changed = false;
                for (int i = Notifications.Count - 1; i >= 0; i--)
                {
                    var item = Notifications[i];
                    if (item.IsApprovalRequired &&
                        item.Id.StartsWith("approval_", StringComparison.Ordinal))
                    {
                        string approvalId = !string.IsNullOrEmpty(item.RelatedId)
                            ? item.RelatedId
                            : item.Id["approval_".Length..];
                        if (!activeSet.Contains(approvalId))
                        {
                            Notifications.RemoveAt(i);
                            changed = true;
                        }
                    }
                }
                if (changed)
                {
                    RecalculateCounts();
                }
            });
        }

        private void RecalculateCounts()
        {
            UnreadCount = Notifications.Count(n => !n.IsRead);
            PendingApprovalCount = Notifications.Count(n => n.IsApprovalRequired);
        }

        private static void RunOnUi(Action action) => UiThread.Run(action);
    }
}
