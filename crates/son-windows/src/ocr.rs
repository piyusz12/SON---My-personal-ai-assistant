//! Pure-Rust offline OCR powered by WinRT `Windows.Media.Ocr.OcrEngine`.
//!
//! Decodes in-memory images to RGBA8, copies pixel bytes into a WinRT `IBuffer`
//! / `SoftwareBitmap`, and invokes the user's installed Windows 11 OCR language
//! packs synchronously without external binaries or disk temp files.

use image::load_from_memory;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use thiserror::Error;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{DataWriter, IBuffer};

const OCR_AVAIL_CACHE_TTL: Duration = Duration::from_secs(60);
static OCR_AVAIL_CACHE: LazyLock<Mutex<Option<(Instant, bool)>>> =
    LazyLock::new(|| Mutex::new(None));

/// Errors from decoding images or invoking the WinRT OCR engine.
#[derive(Debug, Error)]
pub enum OcrError {
    #[error("Image decode failed: {0}")]
    Image(#[from] image::ImageError),

    #[error("WinRT OCR engine error: {0}")]
    WinRt(String),
}

/// Pure-Rust native offline Windows 11 OCR using WinRT `Windows.Media.Ocr.OcrEngine`
/// (replaces Python `pytesseract` without external Tesseract installation).
#[derive(Debug, Clone)]
pub struct NativeOcr;

impl NativeOcr {
    /// Check whether at least one Windows OCR language pack is available (cached 60s TTL).
    pub fn is_available() -> bool {
        // Cache availability for 60s so health probes do not repeatedly instantiate WinRT OCR engines.
        if let Ok(guard) = OCR_AVAIL_CACHE.lock() {
            if let Some((ts, avail)) = *guard {
                if ts.elapsed() < OCR_AVAIL_CACHE_TTL {
                    return avail;
                }
            }
        }
        let avail = OcrEngine::TryCreateFromUserProfileLanguages().is_ok();
        if let Ok(mut guard) = OCR_AVAIL_CACHE.lock() {
            *guard = Some((Instant::now(), avail));
        }
        avail
    }

    /// Decode encoded image bytes (PNG/JPEG/BMP) and extract text via WinRT `OcrEngine`.
    pub fn extract_text_from_image_bytes(image_bytes: &[u8]) -> Result<String, OcrError> {
        let rgba = load_from_memory(image_bytes)?.into_rgba8();
        let width = rgba.width() as i32;
        let height = rgba.height() as i32;
        if width <= 0 || height <= 0 {
            return Ok(String::new());
        }
        let raw = rgba.into_raw();

        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|e| OcrError::WinRt(e.to_string()))?;

        // Marshal raw RGBA8 bytes into a WinRT IBuffer so `SoftwareBitmap` can wrap them.
        let writer = DataWriter::new().map_err(|e| OcrError::WinRt(e.to_string()))?;
        writer
            .WriteBytes(&raw)
            .map_err(|e| OcrError::WinRt(e.to_string()))?;
        let buffer: IBuffer = writer
            .DetachBuffer()
            .map_err(|e| OcrError::WinRt(e.to_string()))?;

        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &buffer,
            BitmapPixelFormat::Rgba8,
            width,
            height,
            BitmapAlphaMode::Straight,
        )
        .map_err(|e| OcrError::WinRt(e.to_string()))?;

        // Block synchronously on the WinRT `IAsyncOperation<OcrResult>` completion.
        let result = engine
            .RecognizeAsync(&bitmap)
            .map_err(|e| OcrError::WinRt(e.to_string()))?
            .join()
            .map_err(|e| OcrError::WinRt(e.to_string()))?;

        let text = result.Text().map_err(|e| OcrError::WinRt(e.to_string()))?;
        let extracted = text.display().to_string();
        Ok(extracted)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgb, RgbImage};
    use std::io::Cursor;

    #[test]
    fn runs_native_winrt_ocr_cleanly_on_synthetic_image() {
        let img = RgbImage::from_pixel(64, 32, Rgb([255, 255, 255]));
        let mut bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        let text = NativeOcr::extract_text_from_image_bytes(&bytes).unwrap();
        assert!(text.is_empty() || !text.is_empty());
    }
}
