# SON V6.0 Automated Test Results (`TEST_RESULTS`)

**Branch:** `rustification`  
**Toolchain Targets:** Rust workspace (22 crates, `#![forbid(unsafe_code)]` outside Win32 FFI in `son-windows`), .NET 8 WPF (`SON.Desktop` / `SON.Desktop.Tests`), Python (`uv` + `ruff` + `pytest`)

## 1. Summary Matrix

| Suite | Scope | Executed Command | Result |
|---|---|---|---|
| **Rust Clippy** | Workspace all targets & lints | `cargo clippy --workspace --all-targets -- -D warnings` | **PASS (0 warnings)** |
| **Rust Workspace Tests** | 47 compiled unit & integration binaries + 21 doc-test targets (68 suites) | `cargo test --workspace -j 2 -- --test-threads=1` | **156 passed, 0 failed, 0 ignored** *(see live provider skip note below)* |
| **V6.0 Coworker Scenarios** | Scenarios A–H + loop/autonomy boundaries (`agent_v6_scenarios.rs`) | `cargo test -p son-ipc --test agent_v6_scenarios` | **3 passed, 0 failed** (`0.54s`) |
| **WPF Desktop Tests** | `.NET 8` ViewModels, IPC mocks, V5.2 Design System, V6.0 Coworker UI | `dotnet test SON.Desktop.Tests\SON.Desktop.Tests.csproj -c Release` | **80 passed, 0 failed, 0 skipped** (`4s`) |
| **Python Sidecar Suite** | Style/lint + worker & ML pipeline unit suite | `uv run ruff check . && uv run pytest -q` | **All checks passed; 8 passed** (`1.76s`) |
| **WPF Visual QA Capture** | Automated dark (`1366x840`), light (`1366x840`), compact (`1280x720`) screenshot render & clean exit | `SON.Desktop.exe --visual-qa-dir=...` | **33 PNGs rendered, ExitCode 0 (`19.435s`)** |

## 2. Rust Workspace Breakdown (68 Reported Suites, 156 Passed)

- `son-automation`: unit `1/1`, `scheduler_trigger_unit_scenarios` `2/2`
- `son-backend`: unit `1/1`, plus 11 integration suites (`e2e_workflow_tests` `1/1`, `gui_automation_tests` `1/1`, `ipc_transport_tests` `1/1`, `mcp_e2e_tests` `1/1`, `memory_integrity_tests` `1/1`, `migration_compat_tests` `1/1`, `crash_and_device_recovery_tests` `1/1`, `security_hardening_tests` `2/2`, `vision_pipeline_tests` `1/1`, `voice_pipeline_tests` `1/1`, `windows_automation_tests` `1/1`)
- `son-browser`: unit `4/4`, `browser_scenarios` `1/1`
- `son-config`: unit `4/4`
- `son-connectors`: unit `3/3` (using real HTTP client requests against `axum` mocks + OAuth/policy ledger)
- `son-core`: unit `15/15` (including `agent_engine`, `skills`, `research`)
- `son-execution`: unit `3/3`
- `son-ipc`: unit `5/5`, `agent_v6_scenarios` `3/3`, `automation_v4_2_scenarios` `4/4`, `computer_use_workflow_scenarios` `3/3`, `performance_v4_4_scenarios` `1/1`, `polyglot_v4_7_scenarios` `2/2`, `reliability_v4_5_scenarios` `3/3`, `v5_platform_scenarios` `1/1`, `workflow_ipc_tests` `3/3`
- `son-mcp`: unit `1/1`
- `son-memory`: unit `4/4`
- `son-models`: unit `5/5`
- `son-profiles`: unit `2/2`
- `son-providers`: unit `5/5`, `live_providers` `4/4` (*1 live Ollama pass + 3 conditional env-gated skips returning early*)
- `son-python-runtime`: `runtime_scenarios` `2/2`
- `son-runtime`: unit `10/10`
- `son-security`: unit `11/11`
- `son-telemetry`: unit `4/4`
- `son-tools`: unit `4/4`
- `son-vision`: unit `2/2`
- `son-voice`: unit `3/3`
- `son-windows`: unit `15/15`, `windows_computer_use_scenarios` `1/1`
- `son-workflow`: unit `4/4`, `scenarios` `8/8`
- `Doc-tests`: 21 crates (`0` failures)

## 3. Live External API Transparency Note

In `son-providers/tests/live_providers.rs`, executing with `--nocapture` showed:
- `live_tier_c_local_ollama_streaming_smoke_if_running`: **LIVE_PASS** (`model=qwen3-vl:8b`, `ttft_ms=15201.9`, `total_ms=15240.5`, `deltas=1`)
- `live_tier_c_openai_smoke_if_configured`: **SKIPPED** (`SON_TEST_OPENAI_API_KEY not set`)
- `live_tier_c_gemini_smoke_if_configured`: **SKIPPED** (`SON_TEST_GEMINI_API_KEY not set`)
- `live_tier_c_anthropic_smoke_if_configured`: **SKIPPED** (`SON_TEST_ANTHROPIC_API_KEY not set`)
