# SON V6.0 Goals, Milestones & Projects Architecture

## Data Model (`son-memory::goals`)

Stored inside the active profile's isolated `son_structured.db` WAL database:

1. **`projects`** (`project_id`, `name`, `description`, `workspace_path`, `status`, `priority`, `summary`, `tags_json`, `created_at`, `updated_at`)
2. **`goals`** (`goal_id`, `project_id`, `title`, `description`, `status`, `priority`, `target_date`, `progress_percent`, `blocker_reason`, `next_action`, `created_at`, `updated_at`)
3. **`milestones`** (`milestone_id`, `goal_id`, `title`, `status`, `due_at`, `completed_at`, `created_at`) — cascade-deleted when parent goal is removed

## Engine Capabilities

- **Automatic Rollup**: Completing a milestone recalculates `goals.progress_percent` and automatically marks the goal `completed` at `100%`.
- **Overdue Detection**: `list_overdue_items(now_rfc3339)` identifies non-completed goals and milestones whose `target_date` / `due_at` has passed.
- **Goal-to-Plan Blueprints**: `goal_to_execution_plan(goal_id)` converts remaining incomplete milestones into ordered `GoalExecutionBlueprint` workflow steps ready for dispatch through `WorkflowEngine`.
- **Agent Grounding**: `active_goals_summary` injects active goals, progress percentages, target dates, and blockers directly into `SonOrchestrator`'s Layer 4 context.
