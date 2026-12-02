use image::load_from_memory;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum VerifierError {
    #[error("Image decode failed: {0}")]
    Decode(#[from] image::ImageError),
}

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

    let mut total_diff = 0u64;
    let mut samples = 0u64;
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let p1 = before.get_pixel(x, y);
            let p2 = after.get_pixel(x, y);
            total_diff += u64::from(p1[0].abs_diff(p2[0]))
                + u64::from(p1[1].abs_diff(p2[1]))
                + u64::from(p1[2].abs_diff(p2[2]));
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
