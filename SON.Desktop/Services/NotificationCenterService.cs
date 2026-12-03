// SON.Desktop/Services/NotificationCenterService.cs — Bounded Centralized Notification & Approval State
using System;
using System.Collections.ObjectModel;
using System.Linq;
using System.Windows;
using CommunityToolkit.Mvvm.ComponentModel;

namespace SON.Desktop.Services
{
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

    public partial class NotificationCenterService : ObservableObject
    {
        private const int MaxNotifications = 150;

        public ObservableCollection<NotificationEntry> Notifications { get; } = new();

        [ObservableProperty]
        private int unreadCount;

        [ObservableProperty]
        private int pendingApprovalCount;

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

        public void SyncPendingApprovalsCount(int backendPendingApprovals)
        {
            RunOnUi(() =>
            {
                int localApprovals = Notifications.Count(n => n.IsApprovalRequired);
                PendingApprovalCount = Math.Max(backendPendingApprovals, localApprovals);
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
