# SON V4.6 — Workflows, Computer Use & Automation Workspaces

## 1. Durable Workflows (`WorkflowsView.xaml` + `WorkflowViewModel.cs`)
- Filterable virtualized workflow list (`All`, `Active`, `AwaitingApproval`, `Paused`, `RecoveryRequired`, `Completed`, `Failed`, `Cancelled`) with derived completion percentages.
- Ordered step execution list showing step dependencies, tool name, risk badge, real status (`Planning`, `WaitingApproval`, `Running`, `Completed`, `Failed`), output preview, and eligible step retry.
- Inline yellow-bordered **Approval Cards** displaying tool, step ID, risk tier, and truncated arguments before `Approve` or `Reject`.
- Monotonic sequence event log (`sinceSeq` incremental polling).

## 2. Computer Use (`ComputerUseView.xaml` + `ComputerUseViewModel.cs`)
- Dedicated workspace surfacing `computer.get_status` application adapters (`BrowserCdp`, `WindowsUia`, `WindowsInputOcr`), enumerated visible windows, on-demand UI Automation tree inspection (`computer.inspect_window`), and single-shot window capture (`computer.capture`).
- **Bounded Image Caching:** Captures decode at bounded `DecodePixelWidth = 760` into a single preview slot and release cleanly on `OnNavigatedFrom()` — zero continuous background capture polling.

## 3. Browser Sessions (`BrowserSessionsView.xaml` + `BrowserSessionsViewModel.cs`)
- Launch isolated Chrome/Edge/Brave sessions via `browser.create_session` (headless/headed toggle), inspect tabs via `browser.list_tabs` / `browser.inspect_tab`, view prompt-injection guard wrappers & Human Gate / CAPTCHA warnings, and close sessions cleanly.

## 4. Automation Center (`AutomationView.xaml` + `AutomationViewModel.cs`)
- Scheduler status pills (`Active`/`Paused`, enabled/total, active runs, approvals, failures), global `Pause All`, `Resume All`, `Stop Active`, virtualized routine list, execution ledger, and monotonic audit events.
- Friendly Routine Editor keeping raw JSON hidden; missed-run, overlap, and directory scope settings reside inside a collapsible `Advanced Schedule & Scope Settings` expander.
- Deleting routines is guarded by `IConfirmationService`.
