//! Vision, OCR, visual grounding, and fail-closed camera privacy crate for SON.
//!
//! Bridges SON to Windows screen capture (`son-windows`), native WinRT OCR,
//! multi-monitor Win32 coordinate mapping, local Ollama multimodal inference,
//! pre/post visual diff verification, and hardware camera privacy controls.

pub mod camera;
pub mod coordinates;
pub mod manager;
pub mod perception;
pub mod privacy;
pub mod verifier;

pub use camera::{CameraCaptureFrame, CameraDeviceInfo, CameraError, CameraManager};
pub use coordinates::{CoordinateMapper, ScreenPoint};
pub use manager::{
    GroundedTarget, VisionAnalysisResult, VisionCapabilityReport, VisionError, VisionManager,
};
pub use perception::{
    ChangeKind, DesktopObservation, FrameChangeReport, FrameDeduplicator, LatestFrame,
    LatestFrameSlot, ObservationSource, WindowSnapshotMeta,
};
pub use privacy::{PrivacyMode, PrivacyState, WebcamPrivacyController};
pub use verifier::{compute_image_delta, ActionDiffReport};
