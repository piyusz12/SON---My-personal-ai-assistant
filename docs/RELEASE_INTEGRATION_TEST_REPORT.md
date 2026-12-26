# SON V6.0 — Release Integration Verification Report

**Test Date:** 2026-12-23  
**Binaries Verified:**
- `C:\AI\SON\target\release\son-backend.exe` (`35,933,184` bytes, SHA-256 `4cd3e3d6...4ff6b3`)
- `C:\AI\SON\SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe` (`284,160` bytes, SHA-256 `fcdac327...666eb`)

This report strictly distinguishes **compilation**, **automated test suites**, **live Release runtime IPC/launch verification**, and **unverified/manual capabilities**.

---

## 1. Automated Test Suite Results

### A. .NET 8 WPF Release Suite
| Suite | Environment | Result | Duration |
|---|---|---|---|
| `SON.Desktop.Tests` (`-c Release --no-restore`) | Sandboxed | **88 passed, 0 failed, 0 skipped** | `3s` |

### B. Rust Workspace Automated Tests (Non-Browser, Sandboxed)
| Target | Result | Duration |
|---|---|---|
| `son-workflow --lib` | **4 passed, 0 failed, 0 ignored** | `0.00s` |
| `son-workflow --test scenarios` | **8 passed, 0 failed, 0 ignored** | `1.03s` |
| `son-ipc --lib` | **5 passed, 0 failed, 0 ignored** | `1.06s` |
| `son-ipc --test agent_v6_scenarios` | **3 passed, 0 failed, 0 ignored** | `0.58s` |
| `son-ipc --test performance_v4_4_scenarios` | **1 passed, 0 failed, 0 ignored** | `2.20s` |
| `son-ipc --test polyglot_v4_7_scenarios` | **2 passed, 0 failed, 0 ignored** | `1.52s` |
| `son-ipc --test qa_system_validation` | **6 passed, 0 failed, 0 ignored** | `21.07s` |
| `son-ipc --test reliability_v4_5_scenarios` | **3 passed, 0 failed, 0 ignored** | `1.77s` |
| `son-ipc --test v5_platform_scenarios` | **1 passed, 0 failed, 0 ignored** | `1.02s` |
| `son-ipc --test workflow_ipc_tests` (4 non-browser tests) | **4 passed** (`computer_use_ipc_auth_and_named_pipe_roundtrip` failed in nested sandbox — see Section 2) | `3.44s` |

---

## 2. Chromium Automation Failure Root-Cause Investigation

**Previously failing test:** `demo_d_and_security_recovery_ipc_tests_26_to_43` (`crates/son-ipc/tests/automation_v4_2_scenarios.rs:677`)  
**Also observed failing in nested sandbox:** `computer_use_ipc_auth_and_named_pipe_roundtrip` (`workflow_ipc_tests.rs:419`) and all 3 tests in `computer_use_workflow_scenarios`.

### Findings
- **Browser availability:** Both Google Chrome (`C:\Program Files\Google\Chrome\Application\chrome.exe`) and Microsoft Edge (`C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe`) are installed and accessible on the host.
- **Exact failure inside sandbox:** `Tool execution failed for 'browser.launch': Chrome DevTools Protocol error: Browser exited early during launch with status exit code: 0xffff7001.` — Chromium's own sandbox/process initialization is rejected by the nested tool sandbox, causing step 1 (`browser.launch`) to fail before the workflow ever reaches step 3 (`browser.click` with `is_form_submit: true`).
- **Outside-sandbox verification (`BypassSandbox: true`, compiled test binaries executed verbatim with zero security weakening):**

| Test Binary / Case | Result Outside Sandbox | Duration |
|---|---|---|
| `automation_v4_2_scenarios` → `demo_d_and_security_recovery_ipc_tests_26_to_43` | **PASS** (exit `0`) | `3.89s` |
| `workflow_ipc_tests` → `computer_use_ipc_auth_and_named_pipe_roundtrip` | **PASS** (exit `0`) | `1.18s` |
| `computer_use_workflow_scenarios` (all 3 tests: `demo_a`, `demo_b/c`, `cu_workflow_approval_gates_dataflow_guard_recovery_and_cancel`) | **PASS (3/3)** (exit `0`) | `8.32s` |

**Conclusion:** **Environment limitation (nested sandbox restriction), NOT an application defect or approval-state regression.** All 5 Chromium and desktop computer-use approval tests pass deterministically on the host desktop.

---

## 3. Live Release Runtime Verification (`son-backend.exe` over `\\.\pipe\son_desktop_ipc`)

Executed via disposable temp `--root-dir`, fresh ephemeral `SON_IPC_TOKEN`, big-endian 4-byte length-prefixed framing (`>I`), and live Ollama at `localhost:11434` (`son-backend.exe` pipe ready in `803.5 ms`).

**Overall score:** **`17/19 PASSED, 2 FAILED`**

| # | Integration Area | Status | Observed Evidence (Real Release Backend) |
|---|---|---|---|
| 1 | `ipc_ping` | **PASS** | `status: "PONG"`, `engine: "rust"`, `version: "3.0.0"` |
| 2 | `handshake_rejects_bad_token` | **PASS** | Returned `status: "UNAUTHORIZED"` on mismatched token |
| 3 | `handshake_authenticated` | **PASS** | `model=qwen3.5:4b`, `profile=prof_default`, `assistant=SON`, `mode=local_only`, `features=15` |
| 4 | `model_list` | **PASS** | `active=qwen3.5:4b`, `count=5` (`mimo-v2.6:latest`, `qwen3.5:4b`, `qwen3-vl:8b`, `nomic-embed-text:latest`, `Qwen3:8b`) |
| 5 | `model_set_and_sync` | **PASS** | Switched to `mimo-v2.6:latest`; subsequent `model_list` reported `mimo-v2.6:latest` |
| 6 | `model_set_rejects_missing` | **PASS** | Rejected `nonexistent-model-xyz:99b` with installed-model diagnostic |
| 7 | `chat_stream_deltas_live_ollama` | **PASS** | Live `qwen3.5:4b` emitted `4` chunks (`kinds=['completed', 'phase', 'text_delta']`), reply `'Release Check Ready.'` |
| 8 | **`chat_stream_metadata_event`** | **FAIL** | **`meta=None`** — `ChatStreamWireEvent::Metadata` is defined in `contracts.rs` and wired in `ChatViewModel.cs`, but **never emitted** anywhere in `crates/son-core/src/orchestrator.rs` |
| 9 | `tool_calls_and_results` | **PASS** | Fast-path `"system info"` executed `get_system_info` (`success: true`, `count=1`); note stream emitted `['completed', 'phase']` without live `tool_call_start`/`tool_result` (ReAct path emits `ToolResult` at `orchestrator.rs:4388`) |
| 10 | `cloud_consent_gate_no_silent_egress` | **PASS** | Dummy `openai_rc_dummy` provider (no real cloud HTTP call made) returned `status=pending_approval`, `cloud_confirmation_required=True`, `privacy_preview` populated, zero egress |
| 11 | `approvals_list_and_invalid_reject` | **PASS** | `pending=0`; invalid `approval_resolve` rejected (`Approval ticket 'appr_nonexistent_rc' not found.`) |
| 12 | `chat_stream_cancel_after_delta` | **PASS** | Received partial `text_delta`, `chat_stream_cancel` returned `cancelled=True`, `final_response.status='cancelled'` |
| 13 | `voice_discovery_and_stop` | **PASS** | `devices=6`, `piper=True`, `english_offline_available=True`, `hindi_hinglish_offline_available=False`, `whisper_binary_found=None`, `voice_stop` returned `stopped=True` |
| 14 | **`conversation_crud_full`** | **FAIL** | `create`, `list`, `rename`, `archive`, and `delete` all **PASS**, **but `conversation.messages` returned `msg_count=0`** after fast-path `"system info"` turn (root cause: `orchestrator.rs:3484` and `:3626` call `record_exchange(...)` instead of `record_conversation_exchange(cid, ...)`) |
| 15 | `workflow_lifecycle_and_planner` | **PASS** | `workflow.create` (`auto_plan: false` & `auto_plan: true` via live Ollama planner), `list`, `get`, `get_events` (`1`), and `cancel` (`state=Cancelled`) all succeeded (`planned_steps=1`) |
| 16 | `profile_identity_isolation_crud` | **PASS** | Created `Nova` (`prof_a5b3f2c901d8`), renamed to `Nova Prime`, verified `conversation.list` isolation (`isolated=True`), switched back and deleted cleanly |
| 17 | `privacy_and_mode_sync` | **PASS** | Updated `operating_mode=hybrid` and `memory_enabled=False`; verified via both `privacy.get` and `profile.get_active` |
| 18 | `backend_restart_and_persistence` | **PASS** | Clean pipe shutdown (`pipe_down=True`), relaunched on same temp root with new token, re-authenticated, retained renamed conversation (`Persisted Across Restart`) and `operating_mode=hybrid` |
| 19 | `system_health_endpoint` | **PASS** | Returned `status=SUCCESS`, `overall=degraded`, `components=20` (optional components unconfigured on fresh temp root) |

---

## 4. Isolated Release WPF + Rust Launch Smoke Test

Launched `SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe` with `SON_ROOT_DIR=<temp_dir>` (zero reads/writes to `%LOCALAPPDATA%\SON`):
- `WPF_PID=20296`, `EXITED=False`, `RESPONDING=True`, `TITLE='SON · SON'`
- Spawned child backend `30272:C:\AI\SON\target\release\son-backend.exe`
- Named Pipe `\\.\pipe\son_desktop_ipc` active (`PIPE_UP=True`), `.ipc_session_token` created (`TOKEN_FILE=True`)
- Lifecycle log recorded `OnStartup started` → `MainWindow.Loaded` → `MainWindow shown successfully` (`CRASH_LOGS=[]`)
- Closing WPF cleanly terminated the child `son-backend.exe` via Windows Job Object (`ORPHAN_BACKEND_AFTER_EXIT=False`).

---

## 5. Mocked / Not Executed Headlessly

- **Mocked / local-only:** Cloud-consent gate test (`#10`) used a dummy `openai_rc_dummy` provider config; **no live paid cloud API HTTP calls** (OpenAI / Anthropic / Gemini / GitHub / Google Calendar OAuth) were executed.
- **Not executed headlessly:** Live microphone audio capture and speaker playback (`voice_listen` / `voice_speak`), plus interactive WPF mouse/keyboard UI walkthrough across all 25 pages (WPF `ViewModel` integration logic was covered by `88/88` automated tests and WPF shell launch/shutdown smoke test).
