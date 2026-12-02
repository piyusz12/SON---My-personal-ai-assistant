#![allow(clippy::expect_used, clippy::unwrap_used)]

use image::{ImageFormat, Rgb, RgbImage};
use son_models::OllamaClient;
use son_security::SecurityAuditLogger;
use son_vision::{compute_image_delta, CoordinateMapper, VisionManager};
use son_windows::{DesktopCaptureState, ScreenInputController, UiaClient, UiaError};
use std::io::Cursor;
use std::sync::Arc;

#[test]
fn gui_capture_environment_coordinates_and_uia_safety() {
    let env = ScreenInputController::check_capture_environment();
    assert!(
        matches!(
            env.state,
            DesktopCaptureState::InteractiveDesktopAvailable
                | DesktopCaptureState::HeadlessSession
                | DesktopCaptureState::SessionDisconnected
                | DesktopCaptureState::SecureDesktopOrLockScreen
                | DesktopCaptureState::AccessDenied
                | DesktopCaptureState::CaptureUnavailable
        ),
        "Unexpected capture environment state"
    );

    // Coordinate mapping stays bounded inside virtual desktop geometry
    let center = CoordinateMapper::normalized_to_physical(0.5, 0.5).unwrap();
    assert!(CoordinateMapper::validate_physical(center.x, center.y).is_ok());
    assert!(CoordinateMapper::normalized_to_physical(-0.1, 0.5).is_err());

    // UIA returns structured WindowNotFound cleanly with zero mutation
    let uia = UiaClient::new();
    let res = uia.invoke_element("__son_missing_gui_target__", Some("Btn"), None);
    assert!(matches!(res, Err(UiaError::WindowNotFound(_))));

    // Visual diff verifies state transition deterministically
    let before = RgbImage::from_pixel(24, 24, Rgb([0, 0, 0]));
    let after = RgbImage::from_pixel(24, 24, Rgb([200, 200, 200]));
    let (mut b1, mut b2) = (Vec::new(), Vec::new());
    before
        .write_to(&mut Cursor::new(&mut b1), ImageFormat::Png)
        .unwrap();
    after
        .write_to(&mut Cursor::new(&mut b2), ImageFormat::Png)
        .unwrap();
    let report = compute_image_delta(&b1, &b2, 5.0).unwrap();
    assert!(report.changed);

    // Non-existent screenshot path fails cleanly instead of hallucinating grounding
    let dir = tempfile::tempdir().unwrap();
    let vm = VisionManager::new(
        Arc::new(OllamaClient::new("http://127.0.0.1:11434")),
        "qwen3-vl:8b",
        Arc::new(SecurityAuditLogger::new(dir.path().join("audit.jsonl"))),
    );
    assert!(vm
        .ocr_image_file(r"C:\AI\SON\nonexistent_frame.png")
        .is_err());
}
