//! Adaptive frame deduplication, latest-frame-wins buffering, and unified desktop observation
//! models for SON V7.0 Live Computer Intelligence.

use crate::verifier::compute_image_delta;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use son_windows::window::WindowBounds;
use son_windows::WindowInfo;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// High-level classification of desktop state changes between consecutive observations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    None,
    Initial,
    AppChanged,
    TitleChanged,
    DialogAppeared,
    WindowMoved,
    ContentChanged,
    SignificantVisualChange,
}

/// Source contributing fields to a [`DesktopObservation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationSource {
    WindowMetadata,
    UiAutomation,
    Ocr,
    BrowserDom,
    VisionModel,
    ScreenshotDelta,
}

/// Lightweight metadata snapshot of the target/active window captured alongside a frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSnapshotMeta {
    pub hwnd: isize,
    pub title: String,
    pub process_name: String,
    pub class_name: String,
    pub bounds: WindowBounds,
}

impl From<&WindowInfo> for WindowSnapshotMeta {
    fn from(info: &WindowInfo) -> Self {
        Self {
            hwnd: info.hwnd,
            title: info.title.clone(),
            process_name: info.process_name.clone(),
            class_name: info.class_name.clone(),
            bounds: info.bounds.clone(),
        }
    }
}

/// Unified, timestamped representation of the desktop state for planning and UI inspection.
///
/// All text derived from screen content (`title`, `ui_summary`, `ocr_text`, `browser_summary`,
/// `vision_summary`) is **untrusted external data** and must be fenced before entering LLM prompts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopObservation {
    pub frame_seq: u64,
    pub timestamp_epoch_ms: u64,
    pub sources: Vec<ObservationSource>,
    pub window: Option<WindowSnapshotMeta>,
    pub change_kind: ChangeKind,
    pub mean_abs_diff: f64,
    pub meaningful_change: bool,
    pub ui_summary: String,
    pub ocr_text: String,
    pub browser_summary: String,
    pub vision_summary: String,
    pub frame_width: u32,
    pub frame_height: u32,
    pub capture_ms: f64,
    pub perception_ms: f64,
}

/// Classification outcome returned by [`FrameDeduplicator::evaluate`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameChangeReport {
    pub frame_seq: u64,
    pub change_kind: ChangeKind,
    pub mean_abs_diff: f64,
    pub meaningful: bool,
}

/// Adaptive frame change detector avoiding redundant VLM calls on static screens.
#[derive(Debug)]
pub struct FrameDeduplicator {
    min_mean_delta: f64,
    significant_delta: f64,
    prev_jpeg: Option<Vec<u8>>,
    prev_window: Option<WindowSnapshotMeta>,
    seq: u64,
}

impl FrameDeduplicator {
    pub fn new(min_mean_delta: f64, significant_delta: f64) -> Self {
        Self {
            min_mean_delta: min_mean_delta.max(0.1),
            significant_delta: significant_delta.max(min_mean_delta.max(0.1)),
            prev_jpeg: None,
            prev_window: None,
            seq: 0,
        }
    }

    /// Reset comparison history (e.g., when a new live session starts or monitor changes).
    pub fn reset(&mut self) {
        self.prev_jpeg = None;
        self.prev_window = None;
    }

    /// Evaluate the incoming frame against the previous relevant frame and window metadata.
    pub fn evaluate(
        &mut self,
        jpeg_bytes: &[u8],
        next_window: Option<&WindowSnapshotMeta>,
    ) -> FrameChangeReport {
        self.seq = self.seq.saturating_add(1);
        let frame_seq = self.seq;

        let Some(prev_bytes) = self.prev_jpeg.as_deref() else {
            self.prev_jpeg = Some(jpeg_bytes.to_vec());
            self.prev_window = next_window.cloned();
            return FrameChangeReport {
                frame_seq,
                change_kind: ChangeKind::Initial,
                mean_abs_diff: 255.0,
                meaningful: true,
            };
        };

        let mut change_kind = classify_window_change(self.prev_window.as_ref(), next_window);
        let mean_abs_diff = match compute_image_delta(prev_bytes, jpeg_bytes, self.min_mean_delta) {
            Ok(report) => report.mean_abs_diff,
            Err(_) => self.significant_delta,
        };

        if change_kind == ChangeKind::None {
            if mean_abs_diff >= self.significant_delta {
                change_kind = ChangeKind::SignificantVisualChange;
            } else if mean_abs_diff >= self.min_mean_delta {
                change_kind = ChangeKind::ContentChanged;
            }
        }

        let meaningful = change_kind != ChangeKind::None;
        if meaningful {
            self.prev_jpeg = Some(jpeg_bytes.to_vec());
            self.prev_window = next_window.cloned();
        }

        FrameChangeReport {
            frame_seq,
            change_kind,
            mean_abs_diff,
            meaningful,
        }
    }
}

impl Default for FrameDeduplicator {
    fn default() -> Self {
        Self::new(2.0, 12.0)
    }
}

fn looks_like_dialog(win: &WindowSnapshotMeta) -> bool {
    let class_l = win.class_name.to_ascii_lowercase();
    let title_l = win.title.to_ascii_lowercase();
    class_l == "#32770"
        || title_l.contains("error")
        || title_l.contains("warning")
        || title_l.contains("confirm")
        || title_l.contains("dialog")
        || title_l.contains("save as")
        || title_l.contains("download")
}

fn classify_window_change(
    prev: Option<&WindowSnapshotMeta>,
    next: Option<&WindowSnapshotMeta>,
) -> ChangeKind {
    match (prev, next) {
        (None, Some(_)) => ChangeKind::AppChanged,
        (Some(_), None) => ChangeKind::AppChanged,
        (None, None) => ChangeKind::None,
        (Some(a), Some(b)) => {
            if a.hwnd != b.hwnd && looks_like_dialog(b) {
                ChangeKind::DialogAppeared
            } else if !a.process_name.eq_ignore_ascii_case(&b.process_name) || a.hwnd != b.hwnd {
                ChangeKind::AppChanged
            } else if a.title != b.title {
                ChangeKind::TitleChanged
            } else if a.bounds != b.bounds {
                ChangeKind::WindowMoved
            } else {
                ChangeKind::None
            }
        }
    }
}

/// Ephemeral in-memory frame held inside [`LatestFrameSlot`].
#[derive(Debug, Clone)]
pub struct LatestFrame {
    pub frame_seq: u64,
    pub captured_at_ms: u64,
    pub width: u32,
    pub height: u32,
    pub jpeg_bytes: Vec<u8>,
    pub window: Option<WindowSnapshotMeta>,
}

/// Bounded single-slot latest-frame-wins queue preventing stale screenshot buildup.
#[derive(Debug, Clone, Default)]
pub struct LatestFrameSlot {
    inner: Arc<Mutex<Option<LatestFrame>>>,
    dropped_stale: Arc<AtomicU64>,
    published_total: Arc<AtomicU64>,
}

impl LatestFrameSlot {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the buffered frame with `frame`. Returns `true` if an unconsumed older frame was dropped.
    pub fn publish(&self, frame: LatestFrame) -> bool {
        self.published_total.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.inner.lock();
        let replaced = guard.replace(frame).is_some();
        if replaced {
            self.dropped_stale.fetch_add(1, Ordering::Relaxed);
        }
        replaced
    }

    /// Consume and remove the latest frame, leaving the slot empty.
    pub fn take_latest(&self) -> Option<LatestFrame> {
        self.inner.lock().take()
    }

    /// Clone the latest frame without removing it (e.g., for ephemeral UI preview).
    pub fn peek_latest(&self) -> Option<LatestFrame> {
        self.inner.lock().clone()
    }

    /// Immediately discard any retained frame pixels (e.g., pause, stop, kill switch).
    pub fn clear(&self) {
        *self.inner.lock() = None;
    }

    pub fn dropped_stale_count(&self) -> u64 {
        self.dropped_stale.load(Ordering::Relaxed)
    }

    pub fn published_total(&self) -> u64 {
        self.published_total.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};
    use std::io::Cursor;

    fn solid_jpeg(r: u8, g: u8, b: u8) -> Vec<u8> {
        let img = ImageBuffer::from_fn(32, 32, |_, _| Rgb([r, g, b]));
        let mut out = Vec::new();
        let mut cursor = Cursor::new(&mut out);
        img.write_to(&mut cursor, image::ImageFormat::Jpeg)
            .expect("encode jpeg");
        out
    }

    fn meta(hwnd: isize, proc_name: &str, title: &str, class_name: &str) -> WindowSnapshotMeta {
        WindowSnapshotMeta {
            hwnd,
            title: title.to_string(),
            process_name: proc_name.to_string(),
            class_name: class_name.to_string(),
            bounds: WindowBounds {
                left: 0,
                top: 0,
                right: 100,
                bottom: 100,
            },
        }
    }

    #[test]
    fn deduplicator_skips_identical_frames_and_detects_dialog_and_visual_changes() {
        let mut dedup = FrameDeduplicator::new(2.0, 12.0);
        let white = solid_jpeg(240, 240, 240);
        let dark = solid_jpeg(10, 10, 10);
        let w1 = meta(1, "code.exe", "planner.rs", "Chrome_WidgetWin_1");
        let w2 = meta(2, "code.exe", "Confirm Save", "#32770");

        let r1 = dedup.evaluate(&white, Some(&w1));
        assert_eq!(r1.change_kind, ChangeKind::Initial);
        assert!(r1.meaningful);

        let r2 = dedup.evaluate(&white, Some(&w1));
        assert_eq!(r2.change_kind, ChangeKind::None);
        assert!(!r2.meaningful);

        let r3 = dedup.evaluate(&white, Some(&w2));
        assert_eq!(r3.change_kind, ChangeKind::DialogAppeared);
        assert!(r3.meaningful);

        let r4 = dedup.evaluate(&dark, Some(&w2));
        assert_eq!(r4.change_kind, ChangeKind::SignificantVisualChange);
        assert!(r4.meaningful);
    }

    #[test]
    fn latest_frame_slot_drops_stale_frames() {
        let slot = LatestFrameSlot::new();
        let make = |seq| LatestFrame {
            frame_seq: seq,
            captured_at_ms: seq * 100,
            width: 32,
            height: 32,
            jpeg_bytes: vec![seq as u8],
            window: None,
        };
        assert!(!slot.publish(make(1)));
        assert!(slot.publish(make(2)));
        assert_eq!(slot.dropped_stale_count(), 1);
        assert_eq!(slot.take_latest().expect("latest").frame_seq, 2);
        assert!(slot.take_latest().is_none());
    }
}
