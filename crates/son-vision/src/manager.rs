//! High-level vision orchestrator bridging SON to screen capture, WinRT OCR, and Ollama Vision.
//!
//! Coordinates GDI screen capture (`son-windows`), SHA-256-cached WinRT OCR wrapped
//! against prompt injection (`son-security`), bounded image resizing, local Ollama
//! multimodal inference with automatic model fallback, visual UI grounding, and
//! pixel-diff verified click/type execution.

use crate::camera::CameraManager;
use crate::coordinates::CoordinateMapper;
use crate::privacy::WebcamPrivacyController;
use crate::verifier::compute_image_delta;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use image::{ImageFormat, Rgb, RgbImage};
use lru::LruCache;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use son_models::{ChatMessage, ChatRequest, OllamaClient, OllamaError};
use son_security::{wrap_untrusted_content, SecurityAuditLogger};
use son_windows::{NativeOcr, SafeFilesystem, ScreenInputController};
use std::fs;
use std::future::Future;
use std::io::Cursor;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;

const MAX_VISION_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const MAX_VISION_DIMENSION: u32 = 1600;
const VISION_NUM_CTX: usize = 2048;
const OCR_CACHE_CAPACITY: usize = 16;
const VISION_PROBE_CACHE_TTL: Duration = Duration::from_secs(60);

/// Diagnostic summary of local Ollama vision model readiness and WinRT OCR availability.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisionCapabilityReport {
    pub vision_model: Option<String>,
    pub model_loaded_and_verified: bool,
    pub live_response_preview: Option<String>,
    pub ocr_available: bool,
    pub available_vision_models: Vec<String>,
    pub rejected_models: Vec<String>,
    pub diagnostic: Option<String>,
}

/// Errors returned by vision capture, OCR, grounding, or Ollama inference operations.
#[derive(Debug, Error)]
pub enum VisionError {
    #[error("Screen or file read failed: {0}")]
    Capture(String),

    #[error("Vision model error: {0}")]
    Model(String),

    #[error("Visual target not found: {0}")]
    TargetNotFound(String),
}

/// Structured output from analyzing a screenshot or image file with a vision model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisionAnalysisResult {
    pub width: u32,
    pub height: u32,
    pub model: String,
    pub analysis: String,
    pub ttft_ms: f64,
}

/// Physical Win32 screen coordinates resolved from a vision model's normalized grounding output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroundedTarget {
    pub found: bool,
    pub norm_x: f64,
    pub norm_y: f64,
    pub physical_x: i32,
    pub physical_y: i32,
    pub reason: String,
}

/// Async vision routing hook enabling `VisionManager` to delegate inference through `ProviderRouter`.
pub type VisionRouteHook = Arc<
    dyn Fn(String, String) -> Pin<Box<dyn Future<Output = Result<(String, String), String>> + Send>>
        + Send
        + Sync,
>;

/// Rust-native screen/image/camera capture, Windows 11 OCR, visual grounding, and Ollama Vision analyzer.
#[derive(Clone)]
pub struct VisionManager {
    ollama: Arc<OllamaClient>,
    vision_model: Arc<Mutex<String>>,
    audit: Arc<SecurityAuditLogger>,
    pub privacy: Arc<WebcamPrivacyController>,
    pub camera: Arc<CameraManager>,
    ocr_cache: Arc<Mutex<LruCache<[u8; 32], String>>>,
    ocr_hits: Arc<AtomicU64>,
    ocr_misses: Arc<AtomicU64>,
    probe_cache: Arc<Mutex<Option<(Instant, VisionCapabilityReport)>>>,
    provider_route_hook: Arc<Mutex<Option<VisionRouteHook>>>,
}

impl std::fmt::Debug for VisionManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VisionManager")
            .field("vision_model", &*self.vision_model.lock())
            .field("ocr_hits", &self.ocr_hits.load(Ordering::Relaxed))
            .field("ocr_misses", &self.ocr_misses.load(Ordering::Relaxed))
            .finish()
    }
}

impl VisionManager {
    pub fn new(
        ollama: Arc<OllamaClient>,
        vision_model: impl Into<String>,
        audit: Arc<SecurityAuditLogger>,
    ) -> Self {
        let privacy = Arc::new(WebcamPrivacyController::default());
        let camera = Arc::new(CameraManager::new(Arc::clone(&privacy)));
        let cap = NonZeroUsize::new(OCR_CACHE_CAPACITY).unwrap_or(NonZeroUsize::MIN);
        Self {
            ollama,
            vision_model: Arc::new(Mutex::new(vision_model.into())),
            audit,
            privacy,
            camera,
            ocr_cache: Arc::new(Mutex::new(LruCache::new(cap))),
            ocr_hits: Arc::new(AtomicU64::new(0)),
            ocr_misses: Arc::new(AtomicU64::new(0)),
            probe_cache: Arc::new(Mutex::new(None)),
            provider_route_hook: Arc::new(Mutex::new(None)),
        }
    }

    /// Attach a `ProviderRouter`-backed async handler so vision requests honor active profile providers & privacy.
    pub fn set_provider_route_hook(&self, hook: VisionRouteHook) {
        *self.provider_route_hook.lock() = Some(hook);
    }

    pub fn ocr_cache_stats(&self) -> (u64, u64, usize) {
        (
            self.ocr_hits.load(Ordering::Relaxed),
            self.ocr_misses.load(Ordering::Relaxed),
            self.ocr_cache.lock().len(),
        )
    }

    pub fn active_vision_model(&self) -> String {
        self.vision_model.lock().clone()
    }

    pub fn set_vision_model(&self, model: impl Into<String>) {
        *self.vision_model.lock() = model.into();
    }

    /// Capture the primary Windows display as a base64-encoded JPEG along with `(width, height)`.
    pub fn capture_screen_base64(&self, quality: u8) -> Result<(String, u32, u32), VisionError> {
        let cap = ScreenInputController::capture_primary_screen_jpeg(quality)
            .map_err(|e| VisionError::Capture(e.to_string()))?;
        let encoded = STANDARD.encode(&cap.jpeg_bytes);
        Ok((encoded, cap.width, cap.height))
    }

    /// Run WinRT OCR on raw image bytes with SHA-256 LRU caching and untrusted-content wrapping.
    pub fn ocr_bytes(&self, image_bytes: &[u8]) -> Result<String, VisionError> {
        // Content-address the image bytes so repeated OCR queries on identical frames hit the LRU cache.
        let hash: [u8; 32] = Sha256::digest(image_bytes).into();
        if let Some(cached) = self.ocr_cache.lock().get(&hash).cloned() {
            self.ocr_hits.fetch_add(1, Ordering::Relaxed);
            return Ok(cached);
        }
        self.ocr_misses.fetch_add(1, Ordering::Relaxed);
        let text = NativeOcr::extract_text_from_image_bytes(image_bytes)
            .map_err(|e| VisionError::Capture(e.to_string()))?;
        // Isolate extracted on-screen text as untrusted data to defend against indirect prompt injection.
        let wrapped = wrap_untrusted_content(
            &text,
            "native_winrt_ocr",
            "ocr_text",
            "vision",
            Some(&self.audit),
        );
        self.ocr_cache.lock().put(hash, wrapped.clone());
        Ok(wrapped)
    }

    /// Capture the primary screen at high quality (90) and extract text via WinRT OCR.
    pub fn ocr_screen(&self) -> Result<String, VisionError> {
        let cap = ScreenInputController::capture_primary_screen_jpeg(90)
            .map_err(|e| VisionError::Capture(e.to_string()))?;
        self.ocr_bytes(&cap.jpeg_bytes)
    }

    /// Validate `image_path` through `SafeFilesystem` and extract text via WinRT OCR.
    pub fn ocr_image_file(&self, image_path: &str) -> Result<String, VisionError> {
        let valid = SafeFilesystem::validate_path(image_path, false)
            .map_err(|e| VisionError::Capture(e.to_string()))?;
        let bytes = fs::read(&valid).map_err(|e| VisionError::Capture(e.to_string()))?;
        self.ocr_bytes(&bytes)
    }

    /// Validate, bound-check, downscale if needed, and analyze an image file using Ollama Vision.
    pub async fn analyze_image_file(
        &self,
        image_path: &str,
        prompt: &str,
    ) -> Result<VisionAnalysisResult, VisionError> {
        // Enforce filesystem jail rules before reading arbitrary user-supplied image paths.
        let valid = SafeFilesystem::validate_path(image_path, false)
            .map_err(|e| VisionError::Capture(e.to_string()))?;
        let bytes = fs::read(&valid).map_err(|e| VisionError::Capture(e.to_string()))?;
        if bytes.is_empty() || bytes.len() > MAX_VISION_IMAGE_BYTES {
            return Err(VisionError::Capture(format!(
                "Image size {} bytes exceeds valid bounds (1..={} bytes)",
                bytes.len(),
                MAX_VISION_IMAGE_BYTES
            )));
        }
        let img =
            image::load_from_memory(&bytes).map_err(|e| VisionError::Capture(e.to_string()))?;
        let (encoded, w, h) = Self::prepare_image_payload(&img, &bytes)?;
        self.analyze_base64(encoded, w, h, prompt, image_path).await
    }

    /// Validate, downscale if needed, and analyze in-memory image bytes without disk writes.
    pub async fn analyze_image_bytes(
        &self,
        bytes: &[u8],
        prompt: &str,
        source_label: &str,
    ) -> Result<VisionAnalysisResult, VisionError> {
        if bytes.is_empty() || bytes.len() > MAX_VISION_IMAGE_BYTES {
            return Err(VisionError::Capture(format!(
                "Image size {} bytes exceeds valid bounds (1..={} bytes)",
                bytes.len(),
                MAX_VISION_IMAGE_BYTES
            )));
        }
        let img = image::load_from_memory(bytes).map_err(|e| VisionError::Capture(e.to_string()))?;
        let (encoded, w, h) = Self::prepare_image_payload(&img, bytes)?;
        self.analyze_base64(encoded, w, h, prompt, source_label).await
    }

    /// Capture the primary desktop and analyze it with the active Ollama vision model.
    pub async fn analyze_screen(&self, prompt: &str) -> Result<VisionAnalysisResult, VisionError> {
        let (b64, width, height) = self.capture_screen_base64(75)?;
        self.analyze_base64(b64, width, height, prompt, "screen_capture")
            .await
    }

    /// Verify local Ollama vision capability and WinRT OCR availability independently (60s cached for passive probes).
    pub async fn check_capability(
        &self,
        run_live_inference: bool,
    ) -> Result<VisionCapabilityReport, VisionError> {
        if !run_live_inference {
            if let Some((ts, ref cached)) = *self.probe_cache.lock() {
                if ts.elapsed() < VISION_PROBE_CACHE_TTL {
                    return Ok(cached.clone());
                }
            }
        }
        let preferred = self.active_vision_model();
        let probe = self
            .ollama
            .probe_vision_models(&preferred)
            .await
            .map_err(|e| VisionError::Model(e.to_string()))?;
        let available: Vec<String> = probe
            .available_vision_models
            .iter()
            .map(|m| m.name.clone())
            .collect();
        let rejected: Vec<String> = probe
            .rejected_models
            .iter()
            .map(|r| format!("{}: {}", r.name, r.reason))
            .collect();
        let selected = probe.selected_model.clone();
        if let Some(ref model) = selected {
            self.set_vision_model(model.clone());
        }

        // Check WinRT OCR independently on a crisp 200x60 synthetic bitmap.
        let mut ocr_img = RgbImage::from_pixel(200, 60, Rgb([255, 255, 255]));
        for x in 10..50 {
            for y in 15..45 {
                ocr_img.put_pixel(x, y, Rgb([20, 40, 200]));
            }
        }
        let mut png_bytes = Vec::new();
        let ocr_ok = ocr_img
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .is_ok()
            && NativeOcr::extract_text_from_image_bytes(&png_bytes).is_ok();

        if !run_live_inference {
            let report = VisionCapabilityReport {
                vision_model: selected,
                model_loaded_and_verified: false,
                live_response_preview: None,
                ocr_available: ocr_ok,
                available_vision_models: available,
                rejected_models: rejected,
                diagnostic: None,
            };
            *self.probe_cache.lock() = Some((Instant::now(), report.clone()));
            return Ok(report);
        }

        let Some(ref model) = selected else {
            return Ok(VisionCapabilityReport {
                vision_model: None,
                model_loaded_and_verified: false,
                live_response_preview: None,
                ocr_available: ocr_ok,
                available_vision_models: available,
                rejected_models: rejected,
                diagnostic: Some("No compatible local vision model found in Ollama.".to_string()),
            });
        };

        let b64 = STANDARD.encode(&png_bytes);
        match self
            .chat_vision_once(
                model,
                &b64,
                "Describe the colored rectangle and background in one brief sentence.",
            )
            .await
        {
            Ok(resp) => {
                let text = resp.message.content.trim().to_string();
                let valid = !text.is_empty();
                Ok(VisionCapabilityReport {
                    vision_model: Some(resp.model),
                    model_loaded_and_verified: valid,
                    live_response_preview: Some(text),
                    ocr_available: ocr_ok,
                    available_vision_models: available,
                    rejected_models: rejected,
                    diagnostic: None,
                })
            }
            Err(e) => Ok(VisionCapabilityReport {
                vision_model: Some(model.clone()),
                model_loaded_and_verified: false,
                live_response_preview: None,
                ocr_available: ocr_ok,
                available_vision_models: available,
                rejected_models: rejected,
                diagnostic: Some(e.to_string()),
            }),
        }
    }

    fn prepare_image_payload(
        img: &image::DynamicImage,
        raw_bytes: &[u8],
    ) -> Result<(String, u32, u32), VisionError> {
        // Pass compact images through untouched; downscale oversized frames to <= 1600px JPEG
        // so local Ollama vision context and latency stay bounded.
        if img.width() <= MAX_VISION_DIMENSION
            && img.height() <= MAX_VISION_DIMENSION
            && raw_bytes.len() <= 4 * 1024 * 1024
        {
            return Ok((STANDARD.encode(raw_bytes), img.width(), img.height()));
        }
        let resized = img.resize(
            MAX_VISION_DIMENSION,
            MAX_VISION_DIMENSION,
            image::imageops::FilterType::Triangle,
        );
        let mut jpeg = Vec::new();
        let mut enc =
            image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut jpeg), 82);
        enc.encode_image(&resized)
            .map_err(|e| VisionError::Capture(e.to_string()))?;
        Ok((STANDARD.encode(&jpeg), resized.width(), resized.height()))
    }

    async fn chat_vision_once(
        &self,
        model: &str,
        b64: &str,
        prompt: &str,
    ) -> Result<son_models::ChatResponse, OllamaError> {
        let mut msg = ChatMessage::user(prompt);
        msg.images = vec![b64.to_string()];
        let req = ChatRequest {
            model: model.to_string(),
            messages: vec![msg],
            tools: Vec::new(),
            temperature: 0.1,
            num_ctx: VISION_NUM_CTX,
            think: Some(false),
        };
        self.ollama.chat(&req).await
    }

    async fn chat_vision_with_local_fallback(
        &self,
        b64: &str,
        prompt: &str,
    ) -> Result<son_models::ChatResponse, VisionError> {
        let primary = self.active_vision_model();
        match self.chat_vision_once(&primary, b64, prompt).await {
            Ok(resp) => Ok(resp),
            Err(first_err) => {
                // If the configured model is missing or errors out, probe Ollama for another
                // vision-capable model and promote it on success.
                if let Ok(probe) = self.ollama.probe_vision_models(&primary).await {
                    if let Some(alt) = probe
                        .selected_model
                        .filter(|m| !m.eq_ignore_ascii_case(&primary))
                    {
                        if let Ok(resp) = self.chat_vision_once(&alt, b64, prompt).await {
                            self.set_vision_model(alt);
                            return Ok(resp);
                        }
                    }
                }
                Err(VisionError::Model(first_err.to_string()))
            }
        }
    }

    async fn analyze_base64(
        &self,
        b64: String,
        width: u32,
        height: u32,
        prompt: &str,
        source: &str,
    ) -> Result<VisionAnalysisResult, VisionError> {
        let full_prompt =
            format!("Analyze this Windows desktop image concisely and answer: {prompt}");
        let hook = self.provider_route_hook.lock().clone();
        let (model_used, raw_text, ttft_ms) = if let Some(route) = hook {
            match route(full_prompt.clone(), b64.clone()).await {
                Ok((m, text)) => (m, text, 0.0),
                Err(hook_err) => {
                    let lower = hook_err.to_ascii_lowercase();
                    if lower.contains("local-only")
                        || lower.contains("privacy")
                        || lower.contains("confirmation")
                        || lower.contains("budget")
                        || lower.contains("quota")
                        || lower.contains("unsupported")
                        || lower.contains("capability")
                    {
                        return Err(VisionError::Model(hook_err));
                    }
                    let resp = self
                        .chat_vision_with_local_fallback(&b64, &full_prompt)
                        .await?;
                    (resp.model, resp.message.content, resp.ttft_ms)
                }
            }
        } else {
            let resp = self
                .chat_vision_with_local_fallback(&b64, &full_prompt)
                .await?;
            (resp.model, resp.message.content, resp.ttft_ms)
        };

        let safe_analysis = wrap_untrusted_content(
            &raw_text,
            source,
            "vision_analysis",
            "vision",
            Some(&self.audit),
        );

        Ok(VisionAnalysisResult {
            width,
            height,
            model: model_used,
            analysis: safe_analysis,
            ttft_ms,
        })
    }

    /// Ground a UI control visually via local vision LLM into physical Win32 coordinates,
    /// returning structured coordinates validated against virtual desktop bounds.
    pub async fn ground_ui_target(
        &self,
        target: &str,
        window_title: Option<&str>,
    ) -> Result<GroundedTarget, VisionError> {
        let (b64, _, _) = self.capture_screen_base64(75)?;
        let win_hint = window_title.unwrap_or("active screen");
        let prompt = format!(
            "Locate UI element '{target}' inside '{win_hint}'. Reply strictly with raw JSON only: {{\"found\": true/false, \"x\": normalized_x_0_to_1, \"y\": normalized_y_0_to_1, \"reason\": \"short explanation\"}}"
        );
        let resp = self.chat_vision_with_local_fallback(&b64, &prompt).await?;
        let raw = resp.message.content.trim();
        let json_slice = extract_first_json_object(raw).unwrap_or(raw);
        let parsed: serde_json::Value = serde_json::from_str(json_slice)
            .map_err(|e| VisionError::Model(format!("Unparseable grounding JSON: {e}")))?;

        let found = parsed
            .get("found")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let reason = parsed
            .get("reason")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if !found {
            return Err(VisionError::TargetNotFound(reason));
        }
        let nx = parsed.get("x").and_then(|v| v.as_f64()).unwrap_or(-1.0);
        let ny = parsed.get("y").and_then(|v| v.as_f64()).unwrap_or(-1.0);
        // Grounding captures the primary display, so map `[0, 1]` against primary monitor metrics.
        let pt = CoordinateMapper::primary_normalized_to_physical(nx, ny)
            .map_err(|e| VisionError::TargetNotFound(e.to_string()))?;

        Ok(GroundedTarget {
            found: true,
            norm_x: nx,
            norm_y: ny,
            physical_x: pt.x,
            physical_y: pt.y,
            reason,
        })
    }

    /// Execute grounded click or text entry with pre/post pixel diff verification (zero blind retry).
    pub async fn visual_interact(
        &self,
        target: &str,
        window_title: Option<&str>,
        action: &str,
        text: Option<&str>,
    ) -> Result<serde_json::Value, VisionError> {
        let grounded = self.ground_ui_target(target, window_title).await?;
        let before = ScreenInputController::capture_primary_screen_jpeg(60)
            .map_err(|e| VisionError::Capture(e.to_string()))?;

        let (x, y) = (grounded.physical_x, grounded.physical_y);
        let act = action.to_ascii_lowercase();
        let text_owned = text.map(ToOwned::to_owned);

        // Offload blocking Win32 `SendInput` calls from the async runtime and constrain
        // the click within a tight 20x20 bounding box centered on the grounded pixel.
        tokio::task::spawn_blocking(move || {
            let bounds = son_windows::window::WindowBounds {
                left: x - 10,
                top: y - 10,
                right: x + 10,
                bottom: y + 10,
            };
            ScreenInputController::click_validated(x, y, false, Some(&bounds))?;
            if act == "type_text" {
                if let Some(txt) = text_owned {
                    ScreenInputController::type_text(&txt)?;
                }
            }
            Ok::<_, son_windows::input::InputError>(())
        })
        .await
        .map_err(|e| VisionError::Capture(e.to_string()))?
        .map_err(|e| VisionError::Capture(e.to_string()))?;

        let after = ScreenInputController::capture_primary_screen_jpeg(60)
            .map_err(|e| VisionError::Capture(e.to_string()))?;
        let diff = compute_image_delta(&before.jpeg_bytes, &after.jpeg_bytes, 0.5)
            .map_err(|e| VisionError::Capture(e.to_string()))?;

        Ok(serde_json::json!({
            "grounded": grounded,
            "visual_changed": diff.changed,
            "mean_abs_diff": diff.mean_abs_diff,
        }))
    }

    /// Translate virtual-desktop normalized `[0.0, 1.0]` coordinates into physical Win32 pixels.
    pub fn map_normalized_point(&self, nx: f64, ny: f64) -> Result<(i32, i32), String> {
        CoordinateMapper::normalized_to_physical(nx, ny)
            .map(|p| (p.x, p.y))
            .map_err(|e| e.to_string())
    }
}

// Extract the first balanced `{...}` object from LLM output while ignoring braces inside strings.
fn extract_first_json_object(raw: &str) -> Option<&str> {
    let start = raw.find('{')?;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (rel_idx, ch) in raw[start..].char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&raw[start..=start + rel_idx]);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::verifier::compute_image_delta;
    use image::{ImageFormat, Rgb, RgbImage};
    use std::io::Cursor;

    #[test]
    fn maps_coordinates_verifies_image_diff_and_keeps_webcam_disabled_by_default() {
        let ctrl = WebcamPrivacyController::default();
        let st = ctrl.tick_standby_check();
        assert!(!st.camera_enabled);

        let cam_mgr = CameraManager::default();
        assert!(cam_mgr.capture_single_frame_and_release(0).is_err());

        let pt = CoordinateMapper::normalized_to_physical(0.5, 0.5).unwrap();
        assert!(pt.x != 0 || pt.y != 0);

        let img1 = RgbImage::from_pixel(16, 16, Rgb([10, 20, 30]));
        let img2 = RgbImage::from_pixel(16, 16, Rgb([200, 210, 220]));
        let mut b1 = Vec::new();
        let mut b2 = Vec::new();
        img1.write_to(&mut Cursor::new(&mut b1), ImageFormat::Png)
            .unwrap();
        img2.write_to(&mut Cursor::new(&mut b2), ImageFormat::Png)
            .unwrap();

        let report = compute_image_delta(&b1, &b2, 5.0).unwrap();
        assert!(report.changed);
        assert!(report.mean_abs_diff > 100.0);
    }

    #[test]
    fn caches_identical_ocr_bytes_across_repeated_calls() {
        let audit_path =
            std::env::temp_dir().join(format!("son_vision_ocr_cache_{}.jsonl", std::process::id()));
        let mgr = VisionManager::new(
            Arc::new(OllamaClient::new("http://127.0.0.1:11434")),
            "qwen3-vl:8b",
            Arc::new(SecurityAuditLogger::new(&audit_path)),
        );
        let img = RgbImage::from_pixel(64, 32, Rgb([255, 255, 255]));
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();

        let _ = mgr.ocr_bytes(&png).unwrap();
        let _ = mgr.ocr_bytes(&png).unwrap();
        let (hits, misses, entries) = mgr.ocr_cache_stats();
        assert_eq!(misses, 1);
        assert_eq!(hits, 1);
        assert_eq!(entries, 1);
        let _ = std::fs::remove_file(&audit_path);
    }
}
