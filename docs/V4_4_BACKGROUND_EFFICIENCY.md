# SON V4.4 — Background Loop, Subsystem & WPF Idle Efficiency

**Subsystems Covered:** [`son-automation`](file:///C:/AI/SON/crates/son-automation/src/engine.rs), [`son-voice`](file:///C:/AI/SON/crates/son-voice/src/audio.rs), [`son-vision`](file:///C:/AI/SON/crates/son-vision/src/manager.rs), [`son-browser`](file:///C:/AI/SON/crates/son-browser/src/manager.rs), [`son-backend`](file:///C:/AI/SON/apps/son-backend/src/main.rs), [`SON.Desktop`](file:///C:/AI/SON/SON.Desktop/ViewModels/HomeViewModel.cs)

---

## 1. Elimination of Unnecessary Fixed-Timer Polling

1. **Adaptive Sleep + Event Wakeup in `AutomationEngine::run_background_loop`:**
   Replaced the unconditional `500 ms` polling timer with [`compute_adaptive_idle_delay`](file:///C:/AI/SON/crates/son-automation/src/engine.rs#L2068-L2145) combined with `tokio::select!` over:
   - `cancel.cancelled()`
   - `wakeup.notified()` (instant wakeup on routine create/update/trigger mutations)
   - `fs_rx.recv()` (OS filesystem events via `notify`)
   - `bus_rx.recv()` (internal `EventBus` events)
   - Adaptive `tokio::time::sleep(sleep_dur)` computed from governor limits (`background_polling_interval_ms`), global pause state (`>= 15s`), next scheduled routine RFC3339 deadline, and active fast-poll process/condition routines (`750 ms`, or `2000 ms` in `BatterySaver`). When zero routines are active or next due time is far out, sleep stretches up to the governor ceiling (`5s–60s`).
2. **Quiet Supervised Idle Maintenance Loop (`son-backend`):**
   [`apps/son-backend/src/main.rs`](file:///C:/AI/SON/apps/son-backend/src/main.rs) registers an `"idle-maintenance"` supervised worker ticking every `30s` and invoking [`SonOrchestrator::run_idle_maintenance_once`](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs#L312-L336), which skips cleanly unless the system is truly idle and below `High` pressure.

---

## 2. Subsystem Bounding & Caching

- **Voice (`son-voice`):** [`list_audio_devices`](file:///C:/AI/SON/crates/son-voice/src/audio.rs) caches WASAPI endpoints for `10s` (`AUDIO_DEVICE_CACHE_TTL`) with explicit `invalidate_audio_device_cache()` and caps PCM recording length at `60s` (`MAX_RECORDED_AUDIO_SECS`).
- **Vision (`son-vision`):** [`VisionManager`](file:///C:/AI/SON/crates/son-vision/src/manager.rs) adds a bounded `16`-entry SHA-256 `ocr_cache` (`ocr_cache_stats()`) and `60s` `VISION_PROBE_CACHE_TTL` capability probe caching.
- **Browser (`son-browser`):** [`BrowserManager::prune_idle_screenshots`](file:///C:/AI/SON/crates/son-browser/src/manager.rs) bounds screenshot retention on idle and exposes `active_session_count()` to governor telemetry.

---

## 3. WPF Desktop Polling & Allocation Reduction

- **[`HomeViewModel`](file:///C:/AI/SON/SON.Desktop/ViewModels/HomeViewModel.cs#L115-L128):** Adjusts hardware telemetry polling delay dynamically from backend `TelemetryIntervalMs` (`2000–15000 ms`), stretching to `6000 ms` when the main window is minimized.
- **[`AutomationViewModel`](file:///C:/AI/SON/SON.Desktop/ViewModels/AutomationViewModel.cs#L225-L260):** Computes string fingerprints for Notifications (`NotificationId:CreatedAt`), Routines (`RoutineId:UpdatedAt:State:Enabled:TotalRuns`), and Pending Approvals (`RunId:State:ApprovalId`), skipping `ObservableCollection.Clear()` + rebuild passes when unchanged.
