# Background Execution & Recovery QA Test Results (Phase 11)

- **Status:** **PASS**

## Verified Mechanisms & Evidence

1. **Window/Tray vs. Background Runtime Posture (`agent_v6_scenarios::scenario_e_to_h...`, `SON.Desktop/App.xaml.cs`, `MainWindow.xaml.cs`):**
   - Verified `runtime.set_posture` transitions (`desktop_ui_active` <-> `ui_closed_tray_resident_background_active`) reflected in `runtime.lifecycle_status` (`background_continuing_when_ui_closed == true`) backed by durable SQLite lease rows (`v6_workflow_leases` in `son-runtime/src/lease_store.rs`).
   - Confirmed `--tray` startup and `RestoreFromMini()` synchronize posture state over IPC rather than using fake UI timers.
2. **Scheduler, DST & Missed-Run Policies (`son-automation::scheduler_trigger_unit_scenarios`, `automation_v4_2_scenarios`):**
   - Verified deterministic clock & DST transitions (`Tests 1–14`), event/filesystem/process triggers (`Tests 15–25`), adaptive idle polling (`performance_v4_4_scenarios`: `<= 1` idle tick in `1.6s`), and `tick_once` promotion of `Queued` runs via `find_queued_run_by_idempotency` without redundant idempotency self-rejection.
3. **Crash / Restart Recovery Without Duplicate Side Effects (`qa_workflow_and_automation_restart_recovery_without_duplicates`, `son-workflow::scenarios::scenario_14_15_16_20...`):**
   - Re-bootstrapped `SonOrchestrator` against the same on-disk SQLite databases after clean shutdown and confirmed persisted workflows, checkpoints, and desktop automations resume/inspect intact with zero duplicate executions.
   - *(Note on OS Shutdown):* As documented, a local Windows user-session runtime executes while the Windows user session is running or resident in tray and does not continue after machine power-off.
