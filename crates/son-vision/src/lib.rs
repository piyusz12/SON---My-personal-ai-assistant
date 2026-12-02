pub mod camera;
pub mod coordinates;
pub mod manager;
pub mod privacy;
pub mod verifier;

pub use camera::{CameraCaptureFrame, CameraDeviceInfo, CameraError, CameraManager};
pub use coordinates::{CoordinateMapper, ScreenPoint};
pub use manager::{
    GroundedTarget, VisionAnalysisResult, VisionCapabilityReport, VisionError, VisionManager,
};
pub use privacy::{PrivacyMode, PrivacyState, WebcamPrivacyController};
pub use verifier::{compute_image_delta, ActionDiffReport};
