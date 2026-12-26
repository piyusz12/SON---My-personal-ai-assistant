# SON V8.3 — Release Readiness & Acceptance Handoff

**Milestone:** Project Skydive — Prototype Completion & Reliability  
**Date:** 2026-12-26  
**Verdict:** **PROTOTYPE FUNCTIONALLY COMPLETE AT LEVEL 1 & LEVEL 2; READY FOR USER LIVE-DESKTOP WALKTHROUGH**  
*(Not claiming OpenAI Skydive feature parity or production certification)*

## 1. Acceptance Criteria Checklist
| Criterion | Status | Evidence |
|---|---|---|
| Real WPF can start & control a Live Session | **PASS (code + visual QA)** | `LiveComputerView.xaml` / `LiveComputerViewModel.cs`, Dark & Light captures inspected |
| Natural-language task + voice push-to-talk review path | **PASS** | Existing `Mic` button + `Use as Goal` button lets user inspect transcript before planning |
| Combines screen / browser / document context with user task | **PASS** | `live.plan_workflow` & `live.multimodal_ask` with untrusted fencing |
| Planner selects registered tools when actions required | **PASS** | Scenario F returns `tools: ["list_open_windows"]` (`4.2 ms`), chat stays `tools: []` |
| Scenario F fixed & reproduced through real IPC | **PASS** | `01_scenario_f_live_ipc_fixed` (`verified: true`, `execution_path: "fast_path"`) |
| Presents plan & requests required approval before file writes | **PASS** | Real `WorkflowEngine` + `ApprovalManager`, `existed_before_approval: false`, rejection writes nothing |
| Executes approved task through WorkflowEngine & PolicyEngine | **PASS** | `ExecutionRouter::route("create_file", ..., &write_ctx)` with real `approval_id` |
| Independently verifies saved file & SHA-256 | **PASS** | `ExecutionRouter::route("read_file", ...)` SHA-256 match (`sha_match: true`, `4.7–5.6 ms`) |
| WPF displays verified output path & Open File / Show Folder | **PASS (code + build)** | `Verified Output Artifact` card wired in `LiveComputerView.xaml` & `LiveComputerViewModel.cs` |
| Kill Switch works during active ops & pending approvals | **PASS** | Revokes pending approval ticket & closes real CDP browser (`88.5 ms`), post-kill approve blocked |
| Existing V7/V8 guarantees preserved | **PASS** | `son-core --lib` `19/19`, `v82` `6/6`, `v83` `6/6`, `son-voice` `9/9`, WPF `93/93`, restart `recovery_required` |
| Automated & real-hardware results reported separately | **PASS** | Separated cleanly in `V8_3_LIVE_WORKFLOW_E2E_REPORT.md` |

## 2. Remaining Defects, Gaps & Next Steps
1. **No `browser.navigate` IPC endpoint exposed yet:** In headless automated E2E, `browser.create_session` lands on `about:blank` so Workflow A fell back honestly to `desktop_observation_fallback`. When a user has a real browser tab open over CDP (or after adding a policy-gated `browser.navigate` action), `source_kind` switches directly to `browser_cdp`.
2. **Release Binary Rebuild Deferred (Locked by Live App):** Close running `SON.Desktop.exe` (PIDs `7520`, `17768`, `30024`) and `son-backend.exe` (PID `27736`) when ready, then run `cargo build --release --bin son-backend`, `dotnet build SON.Desktop\SON.Desktop.csproj -c Release`, and `dotnet test SON.Desktop.Tests\SON.Desktop.Tests.csproj -c Release`, followed by a live interactive click-through of the connected WPF window (Workflow A + `Approve & Save` + `Open File`).
3. **Hardware-Bound Swap Latency:** `qwen3-vl:8b` ↔ `Qwen3:8b` swaps remain ~`46–47 s` on RTX 4060 8 GB VRAM (`OLLAMA_MAX_LOADED_MODELS=1`). Non-visual workflows (`browser_markdown` / `document_summary`) now avoid VLM swaps and plan in `6.9–8.1 s`.
4. **Audio Streaming Caveat:** Overlapping-chunk `faster-whisper` (`750 ms / 150 ms`) is near-real-time chunked STT — NOT native streaming Whisper decoding, and physical room-mic AEC testing remains a manual QA item.
5. **CodeRabbit & Code Signing:** CodeRabbit CLI needs manual `coderabbit auth login` for hosted review; binaries remain unsigned local prototype builds.
