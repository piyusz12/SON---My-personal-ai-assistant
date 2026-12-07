//! Deterministic computer-use adapter selector and policy-gated dispatcher.
//!
//! Role in SON: Called by `son-core` / `HostAgent` when routing browser or desktop GUI
//! actions. Picks between Browser CDP (`BrowserDomCdp`), Windows Native/UIA
//! (`WindowsNativeAndUia`), or bounded screen visual fallback (`ScreenVisualFallback`) and
//! dispatches solely through `ExecutionRouter`.
//! Invariants:
//! - `fallback_to_shell_permitted` is unconditionally `false` on every `AdapterRouteDecision`.
//! - When no adapter matches (or no Chromium binary is found for `browser.launch`), `dispatch`
//!   returns `ExecutionStatus::Unavailable` rather than falling back to shell commands.

use crate::router::{ExecutionContext, ExecutionResult, ExecutionRouter, ExecutionStatus};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use son_browser::{BrowserKind, BrowserManager};
use son_tools::DefensiveToolRegistry;
use son_windows::WindowsComputerUse;
use std::sync::Arc;
use std::time::Instant;

/// Classification of the target surface for a computer-use tool invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseTargetKind {
    BrowserWeb,
    WindowsApplication,
    VisualScreen,
    Unsupported,
}

/// Adapter chosen to execute a computer-use operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectedComputerUseAdapter {
    BrowserDomCdp,
    WindowsNativeAndUia,
    ScreenVisualFallback,
    NoneAvailable,
}

/// Explainable routing decision returned by `ComputerUseRouter::select_adapter`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterRouteDecision {
    pub target: String,
    pub target_kind: ComputerUseTargetKind,
    pub adapter: SelectedComputerUseAdapter,
    pub fallback_to_shell_permitted: bool,
    pub reason: String,
}

/// Unified Computer Use Router selecting Browser DOM (CDP), Native Windows/UIA,
/// or Screen Visual fallback adapters and dispatching strictly through `ExecutionRouter`
/// (which enforces `ActionExecutor`, `SecurityPolicyEngine`, and HITL approvals).
#[derive(Debug, Clone)]
pub struct ComputerUseRouter {
    pub execution: Arc<ExecutionRouter>,
    pub registry: DefensiveToolRegistry,
    pub browser: Arc<BrowserManager>,
    pub windows: Arc<WindowsComputerUse>,
}

impl ComputerUseRouter {
    pub fn new(
        execution: Arc<ExecutionRouter>,
        registry: DefensiveToolRegistry,
        browser: Arc<BrowserManager>,
        windows: Arc<WindowsComputerUse>,
    ) -> Self {
        Self {
            execution,
            registry,
            browser,
            windows,
        }
    }

    /// Deterministically choose the best supported automation adapter for `target_hint`
    /// preferring DOM/CDP -> Native Windows/UIA -> Screen Visual, never unrestricted shell.
    pub fn select_adapter(&self, target_hint: &str, tool_name: &str) -> AdapterRouteDecision {
        let lower_target = target_hint.trim().to_ascii_lowercase();
        let lower_tool = tool_name.trim().to_ascii_lowercase();

        // Route web URLs, `browser.*` tools, and `brsess_*` session targets to isolated Chromium CDP.
        if lower_tool.starts_with("browser.")
            || lower_target.starts_with("http://")
            || lower_target.starts_with("https://")
            || lower_target.starts_with("brsess_")
        {
            if self.browser.installed_browsers().is_empty() && lower_tool == "browser.launch" {
                return AdapterRouteDecision {
                    target: target_hint.to_string(),
                    target_kind: ComputerUseTargetKind::Unsupported,
                    adapter: SelectedComputerUseAdapter::NoneAvailable,
                    fallback_to_shell_permitted: false,
                    reason: "No supported Chromium browser detected on host.".to_string(),
                };
            }
            return AdapterRouteDecision {
                target: target_hint.to_string(),
                target_kind: ComputerUseTargetKind::BrowserWeb,
                adapter: SelectedComputerUseAdapter::BrowserDomCdp,
                fallback_to_shell_permitted: false,
                reason: "Selected isolated Chromium CDP DOM automation adapter.".to_string(),
            };
        }

        // Explicit screen capture/OCR/visual-grounding calls use the bounded visual adapter.
        if lower_tool == "computer.capture_screen"
            || lower_tool == "computer.read_screen"
            || lower_tool == "visual_interact"
        {
            return AdapterRouteDecision {
                target: target_hint.to_string(),
                target_kind: ComputerUseTargetKind::VisualScreen,
                adapter: SelectedComputerUseAdapter::ScreenVisualFallback,
                fallback_to_shell_permitted: false,
                reason: "Selected bounded screen observation & visual fallback adapter."
                    .to_string(),
            };
        }

        // Remaining `computer.*` and `uia_*` actions route to Windows Native + UI Automation APIs.
        if lower_tool.starts_with("computer.") || lower_tool.starts_with("uia_") {
            return AdapterRouteDecision {
                target: target_hint.to_string(),
                target_kind: ComputerUseTargetKind::WindowsApplication,
                adapter: SelectedComputerUseAdapter::WindowsNativeAndUia,
                fallback_to_shell_permitted: false,
                reason: "Selected Windows Native API + UI Automation adapter.".to_string(),
            };
        }

        AdapterRouteDecision {
            target: target_hint.to_string(),
            target_kind: ComputerUseTargetKind::Unsupported,
            adapter: SelectedComputerUseAdapter::NoneAvailable,
            fallback_to_shell_permitted: false,
            reason: format!(
                "No supported computer-use adapter for target '{target_hint}' / tool '{tool_name}'; shell bypass is forbidden."
            ),
        }
    }

    /// Returns the list of detected Chromium-family browser kinds on the host.
    pub fn browser_kinds_available(&self) -> Vec<BrowserKind> {
        self.browser
            .installed_browsers()
            .into_iter()
            .map(|b| b.kind)
            .collect()
    }

    /// Execute a computer-use operation strictly through `ExecutionRouter` (`PolicyEngine` gated).
    pub async fn dispatch(
        &self,
        tool_name: &str,
        target_hint: &str,
        arguments: Value,
        ctx: &ExecutionContext,
    ) -> ExecutionResult {
        let start = Instant::now();
        let route = self.select_adapter(target_hint, tool_name);
        if route.adapter == SelectedComputerUseAdapter::NoneAvailable {
            return ExecutionResult {
                status: ExecutionStatus::Unavailable,
                output: None,
                error: Some(route.reason),
                tier_used: None,
                tool_name: tool_name.to_string(),
                duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                approval_id: None,
                verified: false,
            };
        }

        self.execution.route(tool_name, arguments, ctx).await
    }
}
