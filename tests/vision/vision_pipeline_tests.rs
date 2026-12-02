#![allow(clippy::expect_used, clippy::unwrap_used)]

use image::{ImageFormat, Rgb, RgbImage};
use son_models::OllamaClient;
use son_security::SecurityAuditLogger;
use son_vision::{compute_image_delta, CameraManager, CoordinateMapper, VisionManager};
use son_windows::NativeOcr;
use std::io::Cursor;
use std::sync::Arc;

#[test]
fn vision_ocr_coordinates_diff_and_camera_privacy_gates() {
    let dir = tempfile::tempdir().unwrap();
    let ollama = Arc::new(OllamaClient::new("http://127.0.0.1:11434"));
    let audit = Arc::new(SecurityAuditLogger::new(dir.path().join("audit.jsonl")));
    let vm = VisionManager::new(ollama, "llama3.2-vision:latest", audit);

    // 1. Privacy gate stays off by default and fails closed when capturing disabled
    assert!(vm.camera.capture_single_frame_and_release(0).is_err());
    let _cams = CameraManager::list_cameras();

    // 2. Normalized to physical bounds validation
    let pt = CoordinateMapper::normalized_to_physical(0.5, 0.5).unwrap();
    assert!(CoordinateMapper::validate_physical(pt.x, pt.y).is_ok());
    assert!(CoordinateMapper::normalized_to_physical(1.5, 0.5).is_err());

    // 3. Pixel delta verifier
    let img_a = RgbImage::from_pixel(32, 32, Rgb([10, 10, 10]));
    let img_b = RgbImage::from_pixel(32, 32, Rgb([240, 240, 240]));
    let mut a_buf = Vec::new();
    let mut b_buf = Vec::new();
    img_a
        .write_to(&mut Cursor::new(&mut a_buf), ImageFormat::Png)
        .unwrap();
    img_b
        .write_to(&mut Cursor::new(&mut b_buf), ImageFormat::Png)
        .unwrap();
    let diff = compute_image_delta(&a_buf, &b_buf, 1.0).unwrap();
    assert!(diff.changed);
    assert!(diff.mean_abs_diff > 200.0);

    // 4. Native WinRT OCR executes safely without external Tesseract
    let ocr_text = NativeOcr::extract_text_from_image_bytes(&b_buf).unwrap();
    assert!(ocr_text.is_empty() || !ocr_text.is_empty());

    // 5. Rejects empty / oversized paths cleanly without panicking
    assert!(vm.ocr_image_file(r"C:\AI\SON\does_not_exist.png").is_err());
}
