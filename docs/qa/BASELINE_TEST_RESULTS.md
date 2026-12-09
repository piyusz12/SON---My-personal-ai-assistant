# Baseline Build & Test Results (Phase 1)

Executed against `C:\AI\SON` on branch `rustification` (`23c7f0b` + preserved working tree) prior to QA defect remediation.

## 1. Rust Workspace Baseline

| Check | Command | Duration | Exit | Result |
|---|---|---:|---:|---|
| Workspace Check | `cargo check --workspace` | 11.11s | 0 | **PASS** (0 errors) |
| Workspace Clippy (All Targets + Features) | `cargo clippy --workspace --all-targets --all-features -- -D warnings` | 0.94s | 0 | **PASS** (0 warnings, 0 errors) |
| Release Build (LTO thin) | `cargo build --workspace --release` | 266.62s | 0 | **PASS** (`target/release/son-backend.exe` produced) |
| Full Workspace Test Suite | `cargo test --workspace -j 2 --no-fail-fast -- --test-threads=1` | 110.61s | 0 | **PASS** — **156 passed, 0 failed, 0 ignored** across **68 suites** |

*Note on live provider tests inside baseline:* `live_providers` runs against real Ollama (`qwen3-vl:8b`: `LIVE_PASS`) and reports explicit `SKIPPED` lines for Anthropic, OpenAI, and Gemini when `SON_TEST_*_API_KEY` environment variables are unset.

## 2. .NET 8 WPF Solution Baseline (`SON.sln`)

| Check | Command | Duration | Exit | Result |
|---|---|---:|---:|---|
| Restore | `dotnet restore SON.sln` | 1.33s | 0 | **PASS** |
| Release Build | `dotnet build SON.sln -c Release --no-restore` | 1.15s | 0 | **PASS** (0 warnings, 0 errors) |
| Test Suite | `dotnet test SON.Desktop.Tests\SON.Desktop.Tests.csproj -c Release --no-build` | 3.89s | 0 | **PASS** — **80 passed, 0 failed, 0 skipped** |

## 3. Python Worker Runtime Baseline (`python/`)

| Check | Command | Duration | Exit | Result |
|---|---|---:|---:|---|
| Ruff Lint | `uv run ruff check .` | <1s | 0 | **PASS** (All checks passed) |
| Ruff Format Check | `uv run ruff format --check .` | <1s | 0 | **PASS** (17 files already formatted) |
| Pytest Suite | `uv run pytest -v` | 2.09s total | 0 | **PASS** — **8 passed, 0 failed** |

*Note:* `mypy` is not configured in `python/pyproject.toml`; `ruff` (`E`, `F`, `I`, `UP`, `B`, `S`) and `pytest` + `jsonschema` are the configured checks.

## 4. Baseline Exploratory Findings Discovered During Live UI & Release Probing

While automated baseline unit/integration tests passed cleanly (`156 Rust + 80 WPF + 8 Python`), live visual launch (`SON.Desktop.exe --visual-qa-dir=...`) and `verify-release.ps1` uncovered **7 real P1/P2 defects** captured in [BUG_REGISTER.md](file:///C:/AI/SON/docs/qa/BUG_REGISTER.md).
