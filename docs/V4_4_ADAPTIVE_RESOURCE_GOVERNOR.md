# SON V4.4 — Adaptive Resource Governor Architecture

**Crate:** [`son-runtime`](file:///C:/AI/SON/crates/son-runtime/src/governor.rs) (`AdaptiveResourceGovernor`) & [`son-config`](file:///C:/AI/SON/crates/son-config/src/lib.rs) (`PerformancePolicyConfig`)  
**Target Hardware:** AMD Ryzen 7 7840HS | NVIDIA GeForce RTX 4060 Laptop GPU (8 GB VRAM) | 16 GB RAM | Windows 11 x64

---

## 1. Runtime Modes & Policy Configuration

[`PerformancePolicyConfig`](file:///C:/AI/SON/crates/son-config/src/lib.rs) defines user-configurable and environment-overridable (`SON_RUNTIME_MODE` or `app_settings.json` `RuntimeMode`) scheduling policies:

| Mode (`RuntimeMode`) | Effective Behavior | Concurrency / Batching / Polling Ceilings |
|---|---|---|
| `Auto` | Inspects AC/battery power & pressure state | Resolves to `BatterySaver` on battery (`battery_present && !on_ac_power` when `battery_aware_execution` enabled or `battery_percent <= 35` or pressure ≥ `Elevated`), otherwise `Balanced` |
| `Balanced` | Everyday desktop interactive responsiveness | Policy baseline (`workflows`, `inference`, `browsers`, `bg_tasks`, `embed_batch`, `telemetry_interval_ms = 4000`) |
| `Performance` | Maximum interactive responsiveness under `Normal` pressure on AC | `(workflows + 1).min(4)`, `(bg_tasks + 2).min(8)`, `(embed_batch * 2).min(32)`, `(poll_ms / 2).max(1000)`, `telemetry_interval_ms = 2000` |
| `BatterySaver` | Minimum wakeups, background & indexing deferral | `workflows = 1`, `inference = 1`, `browsers = 1`, `bg_tasks = 1`, `embed_batch = (embed_batch/2).clamp(2, 8)`, `poll_ms = (poll_ms*3).clamp(10000, 60000)`, `telemetry_interval_ms = 8000`, `defer_indexing = true`, `defer_optional_bg = true` |

---

## 2. Pressure State Classification & Progressive Throttling

[`AdaptiveResourceGovernor::classify_pressure`](file:///C:/AI/SON/crates/son-runtime/src/governor.rs#L198-L224) evaluates live `ResourceTelemetrySample` (`cpu_percent`, `ram_used_bytes`/`ram_total_bytes`, `vram_used_mb`/`vram_total_mb`, `background_queue_depth`) against `ResourcePressureThresholds`:

1. **`Normal`**: Below elevated thresholds; nominal limits for the active mode apply.
2. **`Elevated`** (CPU/RAM/VRAM ≥ elevated threshold or `background_queue_depth >= max_background_tasks * 2`): Halves background tasks (`max(1)`) and embedding batch size (`max(2)`), clamps polling `>= 8000 ms`, `telemetry_interval_ms >= 5000`, sets `defer_optional_background_work = true`.
3. **`High`**: Caps `workflows = 1`, `inference = 1`, `browsers = 1`, `bg_tasks = 1`, `embed_batch <= 4`, `poll_ms >= 15000`, `telemetry_interval_ms >= 8000`, `defer_nonessential_indexing = true`, `defer_optional_background_work = true`.
4. **`Critical`**: Caps `workflows = 1`, `inference = 1`, `browsers = 0`, `bg_tasks = 0`, `embed_batch = 2`, `poll_ms >= 30000`, `telemetry_interval_ms = 10000`, `allow_new_expensive_model_loads = false`, `allow_new_browser_sessions = false`.

---

## 3. IPC & Desktop Integration

- [`ProtocolDispatcher`](file:///C:/AI/SON/crates/son-ipc/src/dispatcher.rs) exposes `runtime.get_status`, `runtime.get_policy`, and `runtime.set_mode`, and embeds governor limits (`runtime_mode`, `effective_mode`, `pressure_state`, `telemetry_interval_ms`, `allow_new_expensive_model_loads`) inside `hardware_telemetry`.
- [`SettingsViewModel`](file:///C:/AI/SON/SON.Desktop/ViewModels/SettingsViewModel.cs) and [`SettingsView.xaml`](file:///C:/AI/SON/SON.Desktop/Views/SettingsView.xaml) provide direct runtime mode selection (`Auto`, `Balanced`, `Performance`, `BatterySaver`) persisted to `app_settings.json` and synchronized via `runtime.set_mode`.
