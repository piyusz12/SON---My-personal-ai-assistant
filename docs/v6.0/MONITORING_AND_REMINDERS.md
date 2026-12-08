# SON V6.0 Monitoring, Reminders & Proactive Alerts

## Monitoring Summary (`monitoring.summary` IPC)

`v5_handlers.rs` aggregates a real-time coworker situational summary scoped to the active user profile:
- Overdue goals & milestones (`StructuredMemory::list_overdue_items`)
- Pending HITL approval tickets (`ApprovalManager::list_pending`)
- Unavailable/degraded subsystem components (`HealthMonitor::snapshot`)
- Recent background routine executions (`AutomationStore::list_recent_runs`)
