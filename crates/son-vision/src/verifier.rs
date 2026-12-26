//! Pure-Rust pre/post screenshot delta verifier for GUI actions.
//!
//! Decodes in-memory before/after frame captures and computes a subsampled mean
//! absolute RGB difference so `VisionManager` can verify whether a click or key
//! injection produced a visible UI state change without writing files to disk.

use image::load_from_memory;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors encountered while decoding screenshots for pixel-delta comparison.
#[derive(Debug, Error)]
pub enum VerifierError {
    #[error("Image decode failed: {0}")]
    Decode(#[from] image::ImageError),
}

/// Result of comparing pre-action and post-action desktop screenshots.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionDiffReport {
    pub changed: bool,
    pub mean_abs_diff: f64,
    pub width: u32,
    pub height: u32,
}

/// Compare pre/post screenshots natively in Rust (`image` crate) to verify visual GUI state changes.
pub fn compute_image_delta(
    before_bytes: &[u8],
    after_bytes: &[u8],
    min_mean_delta: f64,
) -> Result<ActionDiffReport, VerifierError> {
    let before = load_from_memory(before_bytes)?.into_rgb8();
    let after = load_from_memory(after_bytes)?.into_rgb8();

    // Compare over the overlapping dimensions in case display DPI or crop changed slightly.
    let (w, h) = (
        before.width().min(after.width()),
        before.height().min(after.height()),
    );
    if w == 0 || h == 0 {
        return Ok(ActionDiffReport {
            changed: false,
            mean_abs_diff: 0.0,
            width: 0,
            height: 0,
        });
    }

    let bw = before.width() as usize * 3;
    let aw = after.width() as usize * 3;
    let row_bytes = w as usize * 3;
    let b_raw = before.as_raw();
    let a_raw = after.as_raw();
    let mut total_diff = 0u64;
    let mut samples = 0u64;
    // Subsample every 2nd pixel in X and Y (25% pixel coverage) via direct slice scanning
    // instead of per-pixel bounds-checked `get_pixel(x, y)`.
    for y in (0..h as usize).step_by(2) {
        let b_row = &b_raw[y * bw..y * bw + row_bytes];
        let a_row = &a_raw[y * aw..y * aw + row_bytes];
        for (bp, ap) in b_row.as_chunks::<6>().0.iter().zip(a_row.as_chunks::<6>().0.iter()) {
            total_diff += u64::from(bp[0].abs_diff(ap[0]))
                + u64::from(bp[1].abs_diff(ap[1]))
                + u64::from(bp[2].abs_diff(ap[2]));
            samples += 3;
        }
        if (w as usize) % 2 == 1 {
            let last = row_bytes - 3;
            total_diff += u64::from(b_row[last].abs_diff(a_row[last]))
                + u64::from(b_row[last + 1].abs_diff(a_row[last + 1]))
                + u64::from(b_row[last + 2].abs_diff(a_row[last + 2]));
            samples += 3;
        }
    }

    let mean_abs_diff = if samples == 0 {
        0.0
    } else {
        total_diff as f64 / samples as f64
    };
    Ok(ActionDiffReport {
        changed: mean_abs_diff >= min_mean_delta,
        mean_abs_diff,
        width: w,
        height: h,
    })
}
