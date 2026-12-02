# SON V4.1 — Browser Automation & Multi-Application Computer Use Architecture

**Version:** 4.1.0  
**Repository:** `C:\AI\SON` (branch `rustification`)  
**Target Platform:** Windows 11 x64 — AMD Ryzen 7 7840HS (8C/16T), NVIDIA RTX 4060 Laptop GPU (8 GB VRAM), 16 GB DDR5 RAM  
**Primary Runtime:** Rust workspace (`crates/`) + C# .NET 8 WPF (`SON.Desktop`)

---

## 1. Architectural Vision & Layering

SON V4.1 extends the **SON V4 Durable Workflow Engine (`son-workflow`)** with structured, security-gated **Browser Automation (`son-browser`)** and **Multi-Application Windows Automation (`son-windows`)** unified under a **Computer Use Router (`son-execution::computer_use`)**.

Every computer-use action flows strictly through V4 workflows, `DefensiveToolRegistry`, and `SecurityPolicyEngine` — zero shadow automation paths, zero direct shell execution from LLMs, zero credential/cookie imports.

### 9-Layer Pipeline Architecture

```mermaid
flowchart TB
    OBJ["User Objective"]
    PLAN["WorkflowPlanner (son-workflow)<br/>Ollama JSON + Deterministic Fallback"]
    VAL["Validated Workflow DAG (PlanValidator)<br/>Schema + Registered Tools + Authoritative Risk"]
    ROUTER["Computer Use Router (son-execution)<br/>Capability Match -> Policy Check -> Adapter Select"]
    BR["Browser Automation Adapter (son-browser)<br/>CDP WebSocket + Isolated Profile + Network Guard"]
    WIN["Windows App Adapter (son-windows)<br/>Win32 -> UIA -> Input -> OCR/Visual Fallback"]
    SEC["SecurityPolicyEngine + WorkflowSecurityCoordinator<br/>HMAC Approvals + Secret Redaction + Prompt Isolation"]
    OBS["Observation & Result Verification<br/>DOM / UIA / Screen Check + CompletionCondition"]
    CHK["SQLite WorkflowStore Checkpoints & Audit Trail<br/>(son_workflows.db + security_audit.jsonl)"]

    OBJ --> PLAN --> VAL --> ROUTER
    ROUTER --> BR
    ROUTER --> WIN
    BR --> SEC
    WIN --> SEC
    SEC --> OBS --> CHK
```

---

## 2. Module Ownership & Workspace Layout

### 2.1 New Crate: `crates/son-browser`
Zero Python/Node dependencies — implemented natively in async Rust atop `tokio-tungstenite`, `reqwest`, `url`, `scraper`, `sha2`, `son-security`, and `son-tools`:

- **`discovery.rs`**: Detects installed Chromium browsers dynamically (`chrome.exe`, `msedge.exe`, `brave.exe`) on Windows paths without hardcoding assumptions.
- **`policy.rs`**: **Browser Network & Threat Guard**
  - Blocks `file:`, `javascript:`, `data:`, `chrome:`, `edge:`, `about:config`, `vbscript:`, `blob:` (navigation target) and unknown URL schemes fail-closed.
  - Blocks loopback (`127.0.0.1`, `::1`, `localhost`), RFC 1918 private (`10/8`, `172.16/12`, `192.168/16`), CGNAT (`100.64/10`), link-local (`169.254/16`, `fe80::/10`), and cloud IMDS (`169.254.169.254`) by default.
  - Supports **explicit, narrowly scoped local-development origin allowlists** (`host:port` exact allowlist entries) and explicit **host allowlist / denylist** rules.
  - Re-validates DNS resolution + resolved `IpAddr` before every navigation AND on every HTTP/CDP redirect hop (mitigating DNS rebinding and open-redirect SSRF).
  - Detects and blocks CAPTCHA / MFA gates so human intervention handles them (`WaitingForUser`) without anti-bot bypass.
- **`session.rs`**: **Isolated Session & Profile Manager**
  - Enforces an isolated SON user-data directory per session (`<data_dir>/browser_profiles/<session_id>`) unless explicit opt-in persistent profile configured (never imports the user's normal Chrome/Edge profile, cookies, extensions, or saved passwords).
  - Bounds concurrent browser sessions (`max_sessions = 2`) and concurrent tabs (`max_tabs_per_session = 6`) for 16 GB RAM hygiene.
  - Tracks Chromium child process handle (`PID`), monitors exit / crash status, supports clean close, tab listing, clearing ephemeral session profile data, and safe recovery across crashes.
- **`cdp.rs`**: **Chrome DevTools Protocol Client**
  - Connects via WebSocket (`tokio-tungstenite`) to Chromium `--remote-debugging-port=<ephemeral_loopback_port>`.
  - Manages targets/tabs (`Target.createTarget`, `Target.activateTarget`, `Target.closeTarget`, `Target.getTargets`).
  - Executes `Page.navigate`, `Page.reload`, `Page.getNavigationHistory`, `Page.captureScreenshot`, `DOM.getDocument`, structured interactive element discovery (buttons, links, inputs, selects, visible errors, bounding text capped cleanly to avoid DOM bloat), `Runtime.evaluate` (strictly scoped observation/DOM helpers), input/click/fill/select/scroll verification!
- **`transfers.rs`**: **Safe Download & Upload Controller**
  - Designated download root (`<data_dir>/downloads/<session_id>`), strict canonical path-traversal guard, safe filename sanitization, duplicate collision numbering, max file-size limit (`50 MiB` default), magic-byte + extension type inspection (flags executables like `.exe`, `.bat`, `.ps1`, `.msi`, `.vbs`, `.scr`), SHA-256 computation, optional local Windows Defender `MpCmdRun.exe` scan invocation when installed, and NEVER executes downloaded files.
  - Uploads require an explicitly user-selected existing file inside permitted directories, exact destination domain + file path displayed in high-risk approval ticket, never letting webpage text select files.
- **`manager.rs`**: **`BrowserManager`** coordinating sessions, network policy checks, SSRF redirect verification, action verification (`confirm_url`, `confirm_value`, `confirm_element`), prompt-injection sanitization (`wrap_untrusted_content`), and telemetry.

### 2.2 Extensions to `crates/son-windows`
Reuses `WindowManager`, `UiaClient`, `NativeProcessManager`, `ScreenInputController`, `SafeFilesystem`, `NativeOcr`:
- **`ui_automation.rs`**: Adds `read_element_text` (`UIA_TextPatternId` -> `UIA_ValuePatternId` -> `CurrentName`), `select_element` (`UIA_SelectionItemPatternId`), `scroll_element` (`UIA_ScrollPatternId`), and COM-safe focus helper (`SetFocus`).
- **`computer_use.rs`**: **`WindowsComputerUse`** facade providing capability probing (`ApplicationCapability` matrix across Win32 / UIA / DOM / Visual fallback), strict ordered execution strategy (Native API -> UIA -> Browser DOM -> Input -> Visual fallback), verified Notepad/Explorer/Calculator/VS Code adapters without assuming binaries exist.

### 2.3 Computer Use Router (`crates/son-execution/src/computer_use.rs`)
- Routes `ComputerUseTarget::{BrowserTab, WindowsWindow, VisualScreen}` cleanly:
  - Website URL / browser tab -> `BrowserManager` (DOM/CDP adapter)
  - Window title / desktop app -> `WindowsComputerUse` (Native/UIA adapter, verified fallback to OCR/Visual if element unavailable)
  - Enforces permissions via `ActionExecutor` / `SecurityPolicyEngine` — returns structured `ExecutionStatus::Unavailable` or `Failure` instead of silent shell fallback.

---

## 3. Workflow Engine & Policy Integration

All 20 logical actions register in `DefensiveToolRegistry` under `ToolCategory::Browser` / `ToolCategory::Windows` / `ToolCategory::Vision` using normalized dot-notation names compatible with Ollama & JSON workflow plans:

- Browser tools (`son-browser` backed): `browser.launch`, `browser.navigate`, `browser.inspect_page`, `browser.click`, `browser.fill`, `browser.select`, `browser.scroll`, `browser.capture`, `browser.download`, `browser.upload`, `browser.close`
- Computer-use tools (`son-windows` backed): `computer.list_windows`, `computer.inspect_window`, `computer.launch_app`, `computer.activate_window`, `computer.inspect_ui`, `computer.click_element`, `computer.type_text`, `computer.capture_screen`, `computer.read_screen`

### Policy Tier Matrix (`son-security::policy`)
- **LOW (`READ/OBSERVE`):** `browser.inspect_page`, `browser.capture`, `computer.list_windows`, `computer.inspect_window`, `computer.inspect_ui`, `computer.read_screen`, `computer.capture_screen` (camera/capture env checked).
- **MEDIUM (`LOCAL_REVERSIBLE`):** `browser.launch`, `browser.navigate`, `browser.scroll`, `browser.fill`, `browser.select`, `browser.click` (unless external form submit), `browser.download` (sandboxed path, SHA-256, non-executable), `browser.close`, `computer.launch_app`, `computer.activate_window`, `computer.click_element`, `computer.type_text` (local draft).
- **HIGH (`HIGH_IMPACT` — explicit human approval required):** `browser.upload`, `browser.click` with `is_form_submit = true` on external forms, payment/purchase/message/delete operations (`workflow_id`, `step_id`, exact arguments hash, user, session, expiration HMAC-bound).
- **DENIED:** `bypass_execution_policy`, unsafe schemes (`file://`, `javascript:`, `chrome:`, `edge:`), unrestricted shell escape.

---

## 4. Prompt Injection & Untrusted Content Boundary

All DOM text, element labels, page titles, error messages, and screen OCR outputs pass through `son_security::wrap_untrusted_content(...)` with structured risk metadata (`[SECURITY NOTICE: Potential prompt injection patterns ...]`) BEFORE entering LLM planning or chat context. Webpage text can NEVER mutate `WorkflowPlan`, add steps, unlock approvals, or select local paths. Any suggested follow-up requires fresh `WorkflowPlanner` invocation + full `PlanValidator` & `SecurityPolicyEngine` approval.

---

## 5. Desktop IPC & WPF Interface (`SON.Desktop`)

- Extends `ProtocolDispatcher` (`crates/son-ipc`) cleanly with authenticated endpoints:
  `browser.create_session`, `browser.close_session`, `browser.list_sessions`, `browser.list_tabs`, `browser.inspect_tab`, `browser.get_status`, `computer.list_windows`, `computer.inspect_window`, `computer.get_status`, `computer.capture`, `computer.get_capabilities`.
- Extends existing **Workflows** workspace (`SON.Desktop/Views/WorkflowsView.xaml` & `WorkflowViewModel.cs`) with an expandable/tabbed **Computer Use Panel** showing Browser Sessions & Tabs, Visible Applications & Capabilities, Live Observation (screenshot preview + UI elements + status), Detailed Pending Approvals (target site/app + exact action + args), and full workflow checkpoints/steps/events. Zero secrets/cookies/tokens exposed to WPF.
