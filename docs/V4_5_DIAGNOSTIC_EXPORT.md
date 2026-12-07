# SON V4.5 — Local Diagnostic Support Bundle Export

**Implementation:** [`crates/son-ipc/src/diagnostics.rs`](file:///C:/AI/SON/crates/son-ipc/src/diagnostics.rs) & [`SystemHealthViewModel`](file:///C:/AI/SON/SON.Desktop/ViewModels/SystemHealthViewModel.cs)

---

## 1. Zero-Upload, User-Approved Workflow
1. User clicks **Export Support Bundle...** in the WPF **Health** (`SystemHealthView`) screen.
2. Backend executes `diagnostics.preview_bundle` and returns [`DiagnosticBundlePreview`](file:///C:/AI/SON/crates/son-ipc/src/diagnostics.rs#L36-L44) listing included JSON filenames, byte sizes, redacted error count, and explicitly excluded sensitive categories.
3. User must inspect and check confirmation in UI (`confirmed == true`) and choose an explicit local `.zip` destination via `SaveFileDialog`. Unconfirmed `diagnostics.export_bundle` IPC requests are rejected server-side.
4. Backend writes compressed ZIP (`SafeFilesystem::validate_path(dest_path, true)`) and records `DIAGNOSTIC_BUNDLE_EXPORTED` in the security audit trail.

## 2. Included Files & Integrity Manifest (`manifest.json`)
- `bundle_info.json` (SON/backend version, OS/arch, CPU/RAM/GPU summary, runtime mode)
- `health_snapshot.json` (all 19 `ComponentHealthRecord` states & capabilities)
- `diagnostics.json` (redacted `DiagnosticBuffer` snapshot, errors, slow ops, recoveries)
- `circuit_breakers.json` (breaker states & failure counts)
- `supervised_tasks.json` (startup readiness stages, worker states, shutdown history)
- `config_metadata.json` (non-secret operational settings & model names)
- `resource_summary.json` (governor limits, VRAM residency, SQLite integrity reports)
- `manifest.json` (`schema_version = "1.0"`, UTC timestamp, excluded categories, per-file SHA-256 digests)

**Strictly Excluded:** `user_memory`, `conversation_history`, `workflow_content`, `passwords`, `api_keys`, `browser_credentials`, `approval_tokens`, `personal_documents`, `browser_cookies`.
