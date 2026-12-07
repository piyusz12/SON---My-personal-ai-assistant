//! COM Single-Threaded Apartment (STA) Windows UI Automation (`IUIAutomation`) client.
//!
//! Runs all UIA COM calls on a dedicated supervised STA worker thread equipped with
//! a Win32 message pump (`GetMessageW`/`DispatchMessageW`), bounded 10s operation
//! timeouts, and automatic single-worker respawn on hangs or disconnects.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, LazyLock};
use std::thread;
use std::time::Duration;
use thiserror::Error;
use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTextPattern, IUIAutomationTogglePattern,
    IUIAutomationValuePattern, TreeScope_Children, TreeScope_Descendants, UIA_InvokePatternId,
    UIA_SelectionItemPatternId, UIA_TextPatternId, UIA_TogglePatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG,
    PM_NOREMOVE, WM_APP, WM_QUIT,
};

const WM_APP_DISPATCH_UIA: u32 = WM_APP + 1;
const UIA_OP_TIMEOUT: Duration = Duration::from_secs(10);

/// Errors returned by window/element lookup, unsupported UIA patterns, or COM timeouts.
#[derive(Debug, Error)]
pub enum UiaError {
    #[error("No UI window matched query '{0}'.")]
    WindowNotFound(String),

    #[error("UI element not found (zero mutation occurred): {0}")]
    ElementNotFound(String),

    #[error("Requested control pattern '{0}' is not supported by element.")]
    UnsupportedPattern(String),

    #[error("Windows UI Automation COM error: {0}")]
    Com(String),
}

/// Screen-space bounding rectangle of an inspected UI Automation element.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BoundingBox {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Serializable snapshot of a UI Automation element and its supported control patterns.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UIElement {
    pub automation_id: String,
    pub name: String,
    pub class_name: String,
    pub control_type_id: i32,
    pub is_enabled: bool,
    pub is_offscreen: bool,
    pub supported_patterns: Vec<String>,
    pub bounds: BoundingBox,
}

enum UiaCommand {
    InspectWindow {
        window_query: String,
        max_elements: usize,
        reply: mpsc::Sender<Result<Vec<UIElement>, UiaError>>,
    },
    FindAndInvoke {
        window_query: String,
        automation_id: Option<String>,
        name: Option<String>,
        reply: mpsc::Sender<Result<UIElement, UiaError>>,
    },
    FindAndSetValue {
        window_query: String,
        automation_id: Option<String>,
        name: Option<String>,
        value: String,
        reply: mpsc::Sender<Result<UIElement, UiaError>>,
    },
    FindAndToggle {
        window_query: String,
        automation_id: Option<String>,
        name: Option<String>,
        reply: mpsc::Sender<Result<UIElement, UiaError>>,
    },
    FindAndSelect {
        window_query: String,
        automation_id: Option<String>,
        name: Option<String>,
        reply: mpsc::Sender<Result<UIElement, UiaError>>,
    },
    FocusElement {
        window_query: String,
        automation_id: Option<String>,
        name: Option<String>,
        reply: mpsc::Sender<Result<UIElement, UiaError>>,
    },
    ReadText {
        window_query: String,
        automation_id: Option<String>,
        name: Option<String>,
        reply: mpsc::Sender<Result<String, UiaError>>,
    },
}

#[derive(Debug)]
struct UiaWorkerHandle {
    tx: mpsc::Sender<UiaCommand>,
    thread_id: u32,
    join: Option<thread::JoinHandle<()>>,
}

/// Liveness and recovery metrics for the supervised UIA COM STA worker thread.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiaHealthReport {
    pub worker_thread_id: u32,
    pub worker_alive: bool,
    pub restart_count: u32,
    pub consecutive_timeouts: u32,
}

/// Dedicated Single-Threaded Apartment (STA) Windows UI Automation client (`UIAutomationCore.dll`)
/// with native STA message pump, 10s bounded timeout, and self-healing single-worker supervision.
#[derive(Debug)]
pub struct UiaClient {
    worker: Mutex<UiaWorkerHandle>,
    owns_lifetime: bool,
    restart_count: AtomicU32,
    consecutive_timeouts: AtomicU32,
}

impl Default for UiaClient {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for UiaClient {
    fn drop(&mut self) {
        if !self.owns_lifetime {
            return;
        }
        let (tid, join) = {
            let mut guard = self.worker.lock();
            (guard.thread_id, guard.join.take())
        };
        if tid != 0 {
            // SAFETY: Posts standard `WM_QUIT` to our owned STA worker thread so it exits its GetMessageW loop cleanly.
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(handle) = join {
            let _ = handle.join();
        }
    }
}

static SHARED_UIA_CLIENT: LazyLock<UiaClient> = LazyLock::new(|| UiaClient::new_internal(false));

impl UiaClient {
    /// Process-wide shared UIA client backed by a supervised persistent COM STA thread.
    pub fn shared() -> &'static Self {
        &SHARED_UIA_CLIENT
    }

    /// Spawn a dedicated `UiaClient` backed by its own owned COM STA worker thread.
    pub fn new() -> Self {
        Self::new_internal(true)
    }

    fn new_internal(owns_lifetime: bool) -> Self {
        Self {
            worker: Mutex::new(spawn_sta_worker()),
            owns_lifetime,
            restart_count: AtomicU32::new(0),
            consecutive_timeouts: AtomicU32::new(0),
        }
    }

    /// Return current thread liveness, restart count, and consecutive timeout count.
    pub fn health_status(&self) -> UiaHealthReport {
        let guard = self.worker.lock();
        let alive = guard.thread_id != 0 && guard.join.as_ref().is_none_or(|h| !h.is_finished());
        UiaHealthReport {
            worker_thread_id: guard.thread_id,
            worker_alive: alive,
            restart_count: self.restart_count.load(Ordering::Relaxed),
            consecutive_timeouts: self.consecutive_timeouts.load(Ordering::Relaxed),
        }
    }

    /// Safely terminate any stale owned STA thread before spawning one replacement STA worker.
    pub fn reset_worker(&self) -> UiaHealthReport {
        let old = {
            let mut guard = self.worker.lock();
            let old_tid = guard.thread_id;
            let old_join = guard.join.take();
            *guard = spawn_sta_worker();
            (old_tid, old_join)
        };
        if old.0 != 0 {
            // SAFETY: Request prior STA worker exit via WM_QUIT before joining to avoid dual STA workers.
            unsafe {
                let _ = PostThreadMessageW(old.0, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(join) = old.1 {
            let _ = join.join();
        }
        self.restart_count.fetch_add(1, Ordering::Relaxed);
        self.consecutive_timeouts.store(0, Ordering::Relaxed);
        self.health_status()
    }

    fn dispatch<T>(
        &self,
        build_cmd: impl FnOnce(mpsc::Sender<Result<T, UiaError>>) -> UiaCommand,
    ) -> Result<T, UiaError> {
        let (reply, rx) = mpsc::channel();
        let cmd = build_cmd(reply);
        {
            let mut guard = self.worker.lock();
            if let Err(returned) = guard.tx.send(cmd) {
                // Worker crashed or stopped — respawn fresh single STA worker seamlessly.
                let old_join = guard.join.take();
                *guard = spawn_sta_worker();
                drop(old_join);
                self.restart_count.fetch_add(1, Ordering::Relaxed);
                guard
                    .tx
                    .send(returned.0)
                    .map_err(|_| UiaError::Com("UIA STA worker disconnected".to_string()))?;
            }
            if guard.thread_id != 0 {
                // SAFETY: Signals STA worker message queue to wake and drain pending commands.
                unsafe {
                    let _ = PostThreadMessageW(
                        guard.thread_id,
                        WM_APP_DISPATCH_UIA,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
        match rx.recv_timeout(UIA_OP_TIMEOUT) {
            Ok(res) => {
                self.consecutive_timeouts.store(0, Ordering::Relaxed);
                res
            }
            Err(_) => {
                // Reset the STA worker after two consecutive 10s timeouts to recover from wedged COM targets.
                let n = self.consecutive_timeouts.fetch_add(1, Ordering::Relaxed) + 1;
                if n >= 2 {
                    let _ = self.reset_worker();
                }
                Err(UiaError::Com(
                    "UIA operation timed out or STA worker dropped response".to_string(),
                ))
            }
        }
    }

    /// Enumerate up to `max_elements` (clamped 1..=300) descendants inside the matching window.
    pub fn inspect_window(
        &self,
        window_query: &str,
        max_elements: usize,
    ) -> Result<Vec<UIElement>, UiaError> {
        self.dispatch(|reply| UiaCommand::InspectWindow {
            window_query: window_query.to_string(),
            max_elements: max_elements.clamp(1, 300),
            reply,
        })
    }

    /// Trigger `InvokePattern::Invoke()` on a matching control.
    pub fn invoke_element(
        &self,
        window_query: &str,
        automation_id: Option<&str>,
        name: Option<&str>,
    ) -> Result<UIElement, UiaError> {
        self.dispatch(|reply| UiaCommand::FindAndInvoke {
            window_query: window_query.to_string(),
            automation_id: automation_id.map(str::to_string),
            name: name.map(str::to_string),
            reply,
        })
    }

    /// Set a control's text via `ValuePattern::SetValue()`.
    pub fn set_element_value(
        &self,
        window_query: &str,
        automation_id: Option<&str>,
        name: Option<&str>,
        value: &str,
    ) -> Result<UIElement, UiaError> {
        self.dispatch(|reply| UiaCommand::FindAndSetValue {
            window_query: window_query.to_string(),
            automation_id: automation_id.map(str::to_string),
            name: name.map(str::to_string),
            value: value.to_string(),
            reply,
        })
    }

    /// Toggle a checkbox/switch control via `TogglePattern::Toggle()`.
    pub fn toggle_element(
        &self,
        window_query: &str,
        automation_id: Option<&str>,
        name: Option<&str>,
    ) -> Result<UIElement, UiaError> {
        self.dispatch(|reply| UiaCommand::FindAndToggle {
            window_query: window_query.to_string(),
            automation_id: automation_id.map(str::to_string),
            name: name.map(str::to_string),
            reply,
        })
    }

    /// Select a list/tab/radio item via `SelectionItemPattern::Select()`.
    pub fn select_element(
        &self,
        window_query: &str,
        automation_id: Option<&str>,
        name: Option<&str>,
    ) -> Result<UIElement, UiaError> {
        self.dispatch(|reply| UiaCommand::FindAndSelect {
            window_query: window_query.to_string(),
            automation_id: automation_id.map(str::to_string),
            name: name.map(str::to_string),
            reply,
        })
    }

    /// Move keyboard focus to a matching control (or first text control if unspecified) via `SetFocus()`.
    pub fn focus_element(
        &self,
        window_query: &str,
        automation_id: Option<&str>,
        name: Option<&str>,
    ) -> Result<UIElement, UiaError> {
        self.dispatch(|reply| UiaCommand::FocusElement {
            window_query: window_query.to_string(),
            automation_id: automation_id.map(str::to_string),
            name: name.map(str::to_string),
            reply,
        })
    }

    /// Read text from a control via `TextPattern`, `ValuePattern`, or fallback `CurrentName`.
    pub fn read_element_text(
        &self,
        window_query: &str,
        automation_id: Option<&str>,
        name: Option<&str>,
    ) -> Result<String, UiaError> {
        self.dispatch(|reply| UiaCommand::ReadText {
            window_query: window_query.to_string(),
            automation_id: automation_id.map(str::to_string),
            name: name.map(str::to_string),
            reply,
        })
    }
}

fn spawn_sta_worker() -> UiaWorkerHandle {
    let (tx, rx) = mpsc::channel::<UiaCommand>();
    let (tid_tx, tid_rx) = mpsc::channel::<u32>();
    let join = thread::Builder::new()
        .name("son-uia-sta".to_string())
        .spawn(move || sta_worker_loop(rx, tid_tx))
        .ok();
    let thread_id = tid_rx.recv_timeout(Duration::from_secs(2)).unwrap_or(0);
    UiaWorkerHandle {
        tx,
        thread_id,
        join,
    }
}

fn sta_worker_loop(rx: mpsc::Receiver<UiaCommand>, tid_tx: mpsc::Sender<u32>) {
    // SAFETY: Initialize COM STA apartment and ensure a Win32 message queue exists before advertising `GetCurrentThreadId()`.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut msg = MSG::default();
        // `PeekMessageW` creates the thread's Win32 message queue before `PostThreadMessageW` can target it.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let _ = tid_tx.send(GetCurrentThreadId());

        let uia: Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER);

        loop {
            while let Ok(cmd) = rx.try_recv() {
                process_uia_command(&uia, cmd);
            }
            // Block in the STA message pump so COM marshaling and `WM_APP_DISPATCH_UIA` wakeups both work.
            let gm = GetMessageW(&mut msg, None, 0, 0);
            if gm.0 <= 0 {
                break;
            }
            if msg.message != WM_APP_DISPATCH_UIA {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        drop(uia);
        CoUninitialize();
    }
}

fn process_uia_command(uia: &Result<IUIAutomation, windows::core::Error>, cmd: UiaCommand) {
    let Ok(ref automation) = uia else {
        match cmd {
            UiaCommand::InspectWindow { reply, .. } => {
                let _ = reply.send(Err(UiaError::Com(
                    "Failed to instantiate CUIAutomation".to_string(),
                )));
            }
            UiaCommand::FindAndInvoke { reply, .. }
            | UiaCommand::FindAndSetValue { reply, .. }
            | UiaCommand::FindAndToggle { reply, .. }
            | UiaCommand::FindAndSelect { reply, .. }
            | UiaCommand::FocusElement { reply, .. } => {
                let _ = reply.send(Err(UiaError::Com("CUIAutomation unavailable".to_string())));
            }
            UiaCommand::ReadText { reply, .. } => {
                let _ = reply.send(Err(UiaError::Com("CUIAutomation unavailable".to_string())));
            }
        }
        return;
    };

    // SAFETY: Running exclusively on the COM STA thread owning `automation`.
    unsafe {
        match cmd {
            UiaCommand::InspectWindow {
                window_query,
                max_elements,
                reply,
            } => {
                let _ = reply.send(handle_inspect(automation, &window_query, max_elements));
            }
            UiaCommand::FindAndInvoke {
                window_query,
                automation_id,
                name,
                reply,
            } => {
                let res = handle_invoke(
                    automation,
                    &window_query,
                    automation_id.as_deref(),
                    name.as_deref(),
                );
                let _ = reply.send(res);
            }
            UiaCommand::FindAndSetValue {
                window_query,
                automation_id,
                name,
                value,
                reply,
            } => {
                let res = handle_set_value(
                    automation,
                    &window_query,
                    automation_id.as_deref(),
                    name.as_deref(),
                    &value,
                );
                let _ = reply.send(res);
            }
            UiaCommand::FindAndToggle {
                window_query,
                automation_id,
                name,
                reply,
            } => {
                let res = handle_toggle(
                    automation,
                    &window_query,
                    automation_id.as_deref(),
                    name.as_deref(),
                );
                let _ = reply.send(res);
            }
            UiaCommand::FindAndSelect {
                window_query,
                automation_id,
                name,
                reply,
            } => {
                let res = handle_select(
                    automation,
                    &window_query,
                    automation_id.as_deref(),
                    name.as_deref(),
                );
                let _ = reply.send(res);
            }
            UiaCommand::FocusElement {
                window_query,
                automation_id,
                name,
                reply,
            } => {
                let res = handle_focus(
                    automation,
                    &window_query,
                    automation_id.as_deref(),
                    name.as_deref(),
                );
                let _ = reply.send(res);
            }
            UiaCommand::ReadText {
                window_query,
                automation_id,
                name,
                reply,
            } => {
                let res = handle_read_text(
                    automation,
                    &window_query,
                    automation_id.as_deref(),
                    name.as_deref(),
                );
                let _ = reply.send(res);
            }
        }
    }
}

unsafe fn find_window_element(
    uia: &IUIAutomation,
    window_query: &str,
) -> Result<IUIAutomationElement, UiaError> {
    // Prefer direct Win32 HWND resolution first; fall back to scanning UIA desktop children if needed.
    if let Ok(win_info) = crate::window::WindowManager::find_best_window(window_query) {
        if let Ok(elem) = uia.ElementFromHandle(HWND(win_info.hwnd as *mut c_void)) {
            return Ok(elem);
        }
    }

    let root = uia
        .GetRootElement()
        .map_err(|e| UiaError::Com(e.to_string()))?;
    let cond = uia
        .CreateTrueCondition()
        .map_err(|e| UiaError::Com(e.to_string()))?;
    let arr = root
        .FindAll(TreeScope_Children, &cond)
        .map_err(|e| UiaError::Com(e.to_string()))?;
    let count = arr.Length().unwrap_or(0);
    let needle = window_query.trim().to_ascii_lowercase();

    for i in 0..count {
        if let Ok(elem) = arr.GetElement(i) {
            let name = elem
                .CurrentName()
                .map(|b| b.display().to_string())
                .unwrap_or_default();
            if needle.is_empty() || name.to_ascii_lowercase().contains(&needle) {
                return Ok(elem);
            }
        }
    }
    Err(UiaError::WindowNotFound(window_query.to_string()))
}

unsafe fn element_to_model(elem: &IUIAutomationElement) -> UIElement {
    let automation_id = elem
        .CurrentAutomationId()
        .map(|b| b.display().to_string())
        .unwrap_or_default();
    let name = elem
        .CurrentName()
        .map(|b| b.display().to_string())
        .unwrap_or_default();
    let class_name = elem
        .CurrentClassName()
        .map(|b| b.display().to_string())
        .unwrap_or_default();
    let control_type_id = elem.CurrentControlType().map(|c| c.0).unwrap_or(0);
    let is_enabled = elem
        .CurrentIsEnabled()
        .map(|b| b.as_bool())
        .unwrap_or(false);
    let is_offscreen = elem
        .CurrentIsOffscreen()
        .map(|b| b.as_bool())
        .unwrap_or(false);
    let mut supported_patterns = Vec::new();
    if elem.GetCurrentPattern(UIA_InvokePatternId).is_ok() {
        supported_patterns.push("Invoke".to_string());
    }
    if elem.GetCurrentPattern(UIA_ValuePatternId).is_ok() {
        supported_patterns.push("Value".to_string());
    }
    if elem.GetCurrentPattern(UIA_TogglePatternId).is_ok() {
        supported_patterns.push("Toggle".to_string());
    }
    if elem.GetCurrentPattern(UIA_TextPatternId).is_ok() {
        supported_patterns.push("Text".to_string());
    }
    if elem.GetCurrentPattern(UIA_SelectionItemPatternId).is_ok() {
        supported_patterns.push("SelectionItem".to_string());
    }
    let rect: RECT = elem.CurrentBoundingRectangle().unwrap_or_default();
    UIElement {
        automation_id,
        name,
        class_name,
        control_type_id,
        is_enabled,
        is_offscreen,
        supported_patterns,
        bounds: BoundingBox {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        },
    }
}

unsafe fn find_child_element(
    uia: &IUIAutomation,
    win: &IUIAutomationElement,
    automation_id: Option<&str>,
    name: Option<&str>,
) -> Result<IUIAutomationElement, UiaError> {
    let aid_filter = automation_id.filter(|s| !s.is_empty());
    let name_filter = name.filter(|s| !s.is_empty());
    if aid_filter.is_none() && name_filter.is_none() {
        return Err(UiaError::ElementNotFound(
            "Either automation_id or name must be provided".to_string(),
        ));
    }

    let cond = uia
        .CreateTrueCondition()
        .map_err(|e| UiaError::Com(e.to_string()))?;
    let arr = win
        .FindAll(TreeScope_Descendants, &cond)
        .map_err(|e| UiaError::Com(e.to_string()))?;
    let count = arr.Length().unwrap_or(0);
    let mut fuzzy_match: Option<IUIAutomationElement> = None;

    for i in 0..count {
        if let Ok(elem) = arr.GetElement(i) {
            // Return immediately on exact match; keep the first case-insensitive/substring hit as fallback.
            if let Some(target_aid) = aid_filter {
                let current_aid = elem
                    .CurrentAutomationId()
                    .map(|b| b.display().to_string())
                    .unwrap_or_default();
                if current_aid == target_aid {
                    return Ok(elem);
                }
                if fuzzy_match.is_none()
                    && !current_aid.is_empty()
                    && current_aid.eq_ignore_ascii_case(target_aid)
                {
                    fuzzy_match = Some(elem);
                }
            } else if let Some(target_name) = name_filter {
                let current_name = elem
                    .CurrentName()
                    .map(|b| b.display().to_string())
                    .unwrap_or_default();
                if current_name == target_name {
                    return Ok(elem);
                }
                if fuzzy_match.is_none()
                    && !current_name.is_empty()
                    && current_name
                        .to_ascii_lowercase()
                        .contains(&target_name.to_ascii_lowercase())
                {
                    fuzzy_match = Some(elem);
                }
            }
        }
    }

    if let Some(elem) = fuzzy_match {
        return Ok(elem);
    }

    Err(UiaError::ElementNotFound(format!(
        "automation_id={automation_id:?}, name={name:?}"
    )))
}

unsafe fn handle_inspect(
    uia: &IUIAutomation,
    window_query: &str,
    max_elements: usize,
) -> Result<Vec<UIElement>, UiaError> {
    let win = find_window_element(uia, window_query)?;
    let cond = uia
        .CreateTrueCondition()
        .map_err(|e| UiaError::Com(e.to_string()))?;
    let arr = win
        .FindAll(TreeScope_Descendants, &cond)
        .map_err(|e| UiaError::Com(e.to_string()))?;
    let total = (arr.Length().unwrap_or(0) as usize).min(max_elements);
    let mut out = Vec::with_capacity(total);
    for i in 0..total {
        if let Ok(el) = arr.GetElement(i as i32) {
            out.push(element_to_model(&el));
        }
    }
    Ok(out)
}

unsafe fn handle_invoke(
    uia: &IUIAutomation,
    window_query: &str,
    automation_id: Option<&str>,
    name: Option<&str>,
) -> Result<UIElement, UiaError> {
    let win = find_window_element(uia, window_query)?;
    let elem = find_child_element(uia, &win, automation_id, name)?;
    let model = element_to_model(&elem);
    let unk = elem
        .GetCurrentPattern(UIA_InvokePatternId)
        .map_err(|_| UiaError::UnsupportedPattern("InvokePattern".to_string()))?;
    let invoke: IUIAutomationInvokePattern = unk
        .cast()
        .map_err(|_| UiaError::UnsupportedPattern("InvokePattern".to_string()))?;
    invoke.Invoke().map_err(|e| UiaError::Com(e.to_string()))?;
    Ok(model)
}

unsafe fn handle_set_value(
    uia: &IUIAutomation,
    window_query: &str,
    automation_id: Option<&str>,
    name: Option<&str>,
    value: &str,
) -> Result<UIElement, UiaError> {
    let win = find_window_element(uia, window_query)?;
    let elem = find_child_element(uia, &win, automation_id, name)?;
    let model = element_to_model(&elem);
    let unk = elem
        .GetCurrentPattern(UIA_ValuePatternId)
        .map_err(|_| UiaError::UnsupportedPattern("ValuePattern".to_string()))?;
    let val_pat: IUIAutomationValuePattern = unk
        .cast()
        .map_err(|_| UiaError::UnsupportedPattern("ValuePattern".to_string()))?;
    val_pat
        .SetValue(&BSTR::from(value))
        .map_err(|e| UiaError::Com(e.to_string()))?;
    Ok(model)
}

unsafe fn handle_toggle(
    uia: &IUIAutomation,
    window_query: &str,
    automation_id: Option<&str>,
    name: Option<&str>,
) -> Result<UIElement, UiaError> {
    let win = find_window_element(uia, window_query)?;
    let elem = find_child_element(uia, &win, automation_id, name)?;
    let model = element_to_model(&elem);
    let unk = elem
        .GetCurrentPattern(UIA_TogglePatternId)
        .map_err(|_| UiaError::UnsupportedPattern("TogglePattern".to_string()))?;
    let tog: IUIAutomationTogglePattern = unk
        .cast()
        .map_err(|_| UiaError::UnsupportedPattern("TogglePattern".to_string()))?;
    tog.Toggle().map_err(|e| UiaError::Com(e.to_string()))?;
    Ok(model)
}

unsafe fn handle_select(
    uia: &IUIAutomation,
    window_query: &str,
    automation_id: Option<&str>,
    name: Option<&str>,
) -> Result<UIElement, UiaError> {
    let win = find_window_element(uia, window_query)?;
    let elem = find_child_element(uia, &win, automation_id, name)?;
    let model = element_to_model(&elem);
    let unk = elem
        .GetCurrentPattern(UIA_SelectionItemPatternId)
        .map_err(|_| UiaError::UnsupportedPattern("SelectionItemPattern".to_string()))?;
    let sel: IUIAutomationSelectionItemPattern = unk
        .cast()
        .map_err(|_| UiaError::UnsupportedPattern("SelectionItemPattern".to_string()))?;
    sel.Select().map_err(|e| UiaError::Com(e.to_string()))?;
    Ok(model)
}

unsafe fn handle_focus(
    uia: &IUIAutomation,
    window_query: &str,
    automation_id: Option<&str>,
    name: Option<&str>,
) -> Result<UIElement, UiaError> {
    let win = find_window_element(uia, window_query)?;
    let elem = if automation_id.is_some() || name.is_some() {
        find_child_element(uia, &win, automation_id, name)?
    } else {
        find_first_text_control(uia, &win).unwrap_or(win)
    };
    let model = element_to_model(&elem);
    elem.SetFocus().map_err(|e| UiaError::Com(e.to_string()))?;
    Ok(model)
}

unsafe fn handle_read_text(
    uia: &IUIAutomation,
    window_query: &str,
    automation_id: Option<&str>,
    name: Option<&str>,
) -> Result<String, UiaError> {
    let win = find_window_element(uia, window_query)?;
    let elem = if automation_id.is_some() || name.is_some() {
        find_child_element(uia, &win, automation_id, name)?
    } else {
        find_first_text_control(uia, &win).unwrap_or(win)
    };

    if let Ok(unk) = elem.GetCurrentPattern(UIA_TextPatternId) {
        if let Ok(tp) = unk.cast::<IUIAutomationTextPattern>() {
            if let Ok(range) = tp.DocumentRange() {
                if let Ok(bstr) = range.GetText(-1) {
                    return Ok(bstr.display().to_string());
                }
            }
        }
    }
    if let Ok(unk) = elem.GetCurrentPattern(UIA_ValuePatternId) {
        if let Ok(vp) = unk.cast::<IUIAutomationValuePattern>() {
            if let Ok(bstr) = vp.CurrentValue() {
                return Ok(bstr.display().to_string());
            }
        }
    }
    Ok(elem
        .CurrentName()
        .map(|b| b.display().to_string())
        .unwrap_or_default())
}

unsafe fn find_first_text_control(
    uia: &IUIAutomation,
    win: &IUIAutomationElement,
) -> Option<IUIAutomationElement> {
    let cond = uia.CreateTrueCondition().ok()?;
    let arr = win.FindAll(TreeScope_Descendants, &cond).ok()?;
    let count = arr.Length().unwrap_or(0);
    for i in 0..count {
        if let Ok(el) = arr.GetElement(i) {
            if el.GetCurrentPattern(UIA_TextPatternId).is_ok()
                || el.GetCurrentPattern(UIA_ValuePatternId).is_ok()
            {
                return Some(el);
            }
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn reports_structured_window_not_found() {
        let client = UiaClient::new();
        let res = client.inspect_window("__son_nonexistent_uia_window_42__", 10);
        assert!(matches!(res, Err(UiaError::WindowNotFound(_))));
    }
}
