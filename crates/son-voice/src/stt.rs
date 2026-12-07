//! Offline Speech-to-Text engine supporting `whisper-cli.exe` and Windows `System.Speech`.
//!
//! Routes multilingual (English, Hindi, Hinglish/auto) transcription to local
//! `whisper.cpp` GGML models with VAD chunking for long audio, and falls back to
//! offline Windows `System.Speech.Recognition` exclusively for English cultures.

use crate::audio::encode_wav_pcm16_mono;
use crate::vad::segment_speech_pcm_i16;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use thiserror::Error;

/// Provisioning guidance returned when Hindi/Hinglish STT is requested without Whisper weights.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MissingModelDetails {
    pub language: String,
    pub required_model: String,
    pub trusted_source: String,
    pub storage_requirement: String,
    pub config_fields: String,
    pub reason: String,
}

/// Errors returned by offline speech recognition and model validation.
#[derive(Debug, Error)]
pub enum SttError {
    #[error("No offline speech recognizer available for language '{0}': {1}")]
    UnsupportedLanguage(String, String),

    #[error("Missing offline multilingual Whisper model for '{}': {}", .0.language, .0.reason)]
    MissingMultilingualModel(Box<MissingModelDetails>),

    #[error("Speech recognition cancelled before completion.")]
    Cancelled,

    #[error("Speech recognition failed: {0}")]
    RecognitionFailed(String),
}

/// Timestamped phrase segment emitted by Whisper JSON output or VAD chunking.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SttSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Complete transcription output and engine telemetry from an STT run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SttResult {
    pub text: String,
    pub engine: String,
    pub language: String,
    pub detected_language: Option<String>,
    pub segments: Vec<SttSegment>,
    pub duration_ms: f64,
}

/// Availability report for local Whisper binaries/models and Windows English STT.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SttCapabilityReport {
    pub whisper_binary_found: Option<String>,
    pub whisper_model_found: Option<String>,
    pub english_offline_available: bool,
    pub hindi_hinglish_offline_available: bool,
    pub provisioning_guide: Option<String>,
}

/// Offline Speech-to-Text engine supporting native `whisper-cli.exe`/`whisper.exe` + GGML
/// multilingual weights (English, Hindi, Hinglish/auto) with VAD segmentation and cancellation,
/// plus native offline Windows `System.Speech.Recognition` (`en-IN` / `en-US`) for English.
#[derive(Debug, Clone)]
pub struct OfflineSttEngine {
    pub whisper_binary: Option<PathBuf>,
    pub whisper_model: Option<PathBuf>,
}

impl OfflineSttEngine {
    pub fn new(whisper_binary: Option<PathBuf>, whisper_model: Option<PathBuf>) -> Self {
        let bin = whisper_binary
            .filter(|p| p.is_file())
            .or_else(discover_whisper_binary);
        let model = whisper_model
            .filter(|p| p.is_file())
            .or_else(discover_whisper_ggml_model);
        Self {
            whisper_binary: bin,
            whisper_model: model,
        }
    }

    /// Report whether English and multilingual Hindi/Hinglish offline STT are ready.
    pub fn capability_report(&self) -> SttCapabilityReport {
        let multilingual_ready = self.whisper_binary.is_some() && self.whisper_model.is_some();
        let guide = if multilingual_ready {
            None
        } else {
            Some(Self::provisioning_instructions())
        };
        SttCapabilityReport {
            whisper_binary_found: self
                .whisper_binary
                .as_ref()
                .map(|p| p.display().to_string()),
            whisper_model_found: self.whisper_model.as_ref().map(|p| p.display().to_string()),
            english_offline_available: true,
            hindi_hinglish_offline_available: multilingual_ready,
            provisioning_guide: guide,
        }
    }

    /// Return human-readable setup instructions for provisioning `whisper-cli.exe` and GGML weights.
    pub fn provisioning_instructions() -> String {
        "Place whisper-cli.exe (from ggerganov/whisper.cpp official release) and ggml-medium.bin \
         or ggml-small.bin (~488 MB - 1.5 GB disk, ~1.5 - 2.5 GB RAM/VRAM) from \
         https://huggingface.co/ggerganov/whisper.cpp under C:\\AI\\SON\\models\\, then set \
         [voice] whisper_cli_path / whisper_model_path in config/son.toml or SON_WHISPER_CLI / SON_WHISPER_MODEL."
            .to_string()
    }

    /// Transcribe 16 kHz mono PCM samples offline for the requested language.
    pub fn transcribe_pcm16(
        &self,
        samples_16khz: &[i16],
        language: &str,
    ) -> Result<SttResult, SttError> {
        self.transcribe_pcm16_cancellable(samples_16khz, language, &AtomicBool::new(false))
    }

    /// Transcribe 16 kHz mono PCM samples with VAD segmentation (>12s) and cooperative cancellation.
    pub fn transcribe_pcm16_cancellable(
        &self,
        samples_16khz: &[i16],
        language: &str,
        cancel: &AtomicBool,
    ) -> Result<SttResult, SttError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(SttError::Cancelled);
        }
        // Check silence / VAD segmentation for long or multi-part recordings (> 12s).
        if samples_16khz.len() > 16_000 * 12 {
            let chunks = segment_speech_pcm_i16(samples_16khz, 16_000, 0.012, 800);
            if chunks.is_empty() {
                return Ok(SttResult {
                    text: String::new(),
                    engine: "energy_vad_silence".to_string(),
                    language: language.to_string(),
                    detected_language: None,
                    segments: Vec::new(),
                    duration_ms: 0.0,
                });
            }
            let started = Instant::now();
            let mut texts = Vec::new();
            let mut all_segments = Vec::new();
            let mut engine_used = String::new();
            let mut detected_lang = None;
            for seg in chunks {
                if cancel.load(Ordering::SeqCst) {
                    return Err(SttError::Cancelled);
                }
                let slice = &samples_16khz[seg.start_sample..seg.end_sample];
                let res = self.transcribe_chunk_pcm16(slice, language)?;
                if engine_used.is_empty() {
                    engine_used = res.engine;
                }
                if detected_lang.is_none() {
                    detected_lang = res.detected_language;
                }
                if !res.text.trim().is_empty() {
                    texts.push(res.text.trim().to_string());
                    all_segments.push(SttSegment {
                        start_ms: seg.start_ms,
                        end_ms: seg.end_ms,
                        text: res.text.trim().to_string(),
                    });
                }
            }
            return Ok(SttResult {
                text: texts.join(" "),
                engine: engine_used,
                language: language.to_string(),
                detected_language: detected_lang,
                segments: all_segments,
                duration_ms: started.elapsed().as_secs_f64() * 1000.0,
            });
        }

        self.transcribe_chunk_pcm16(samples_16khz, language)
    }

    fn transcribe_chunk_pcm16(
        &self,
        samples_16khz: &[i16],
        language: &str,
    ) -> Result<SttResult, SttError> {
        let wav = encode_wav_pcm16_mono(samples_16khz, 16_000);
        let tmp =
            std::env::temp_dir().join(format!("son_stt_{}.wav", uuid::Uuid::new_v4().simple()));
        fs::write(&tmp, &wav).map_err(|e| SttError::RecognitionFailed(e.to_string()))?;
        let res = self.transcribe_wav_file(&tmp, language);
        let _ = fs::remove_file(&tmp);
        res
    }

    /// Transcribe an existing WAV file via local `whisper-cli.exe` or Windows `System.Speech`.
    pub fn transcribe_wav_file(
        &self,
        wav_path: &Path,
        language: &str,
    ) -> Result<SttResult, SttError> {
        let start = Instant::now();
        let lang = language.trim().to_ascii_lowercase();
        let is_multilingual_req = matches!(lang.as_str(), "hi" | "hindi" | "hinglish" | "auto");

        if let (Some(bin), Some(model)) = (&self.whisper_binary, &self.whisper_model) {
            let whisper_lang = match lang.as_str() {
                "hindi" | "hi" => "hi",
                "hinglish" | "auto" | "" => "auto",
                "en-in" | "en-us" | "en" | "english" => "en",
                other => other,
            };
            let json_prefix =
                std::env::temp_dir().join(format!("son_wjson_{}", uuid::Uuid::new_v4().simple()));
            let mut args = vec![
                "-m".to_string(),
                model.display().to_string(),
                "-f".to_string(),
                wav_path.display().to_string(),
                "-l".to_string(),
                whisper_lang.to_string(),
                "-oj".to_string(),
                "-of".to_string(),
                json_prefix.display().to_string(),
            ];
            // Bias Whisper toward mixed Devanagari/Latin vocabulary when Hinglish is requested.
            if lang == "hinglish" {
                args.push("--prompt".to_string());
                args.push("Hinglish Hindi English mixed speech नमस्ते thank you".to_string());
            }
            let out = Command::new(bin)
                .args(&args)
                .output()
                .map_err(|e| SttError::RecognitionFailed(e.to_string()))?;

            let json_file = PathBuf::from(format!("{}.json", json_prefix.display()));
            let parsed_json = fs::read_to_string(&json_file).ok();
            let _ = fs::remove_file(&json_file);

            if out.status.success() {
                let (text, segments, detected_lang) = if let Some(raw_json) = parsed_json {
                    parse_whisper_json(&raw_json)
                } else {
                    (
                        String::from_utf8_lossy(&out.stdout).trim().to_string(),
                        Vec::new(),
                        None,
                    )
                };
                return Ok(SttResult {
                    text,
                    engine: "whisper_cpp_cli".to_string(),
                    language: language.to_string(),
                    detected_language: detected_lang,
                    segments,
                    duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                });
            }
            if is_multilingual_req {
                return Err(SttError::RecognitionFailed(
                    String::from_utf8_lossy(&out.stderr).trim().to_string(),
                ));
            }
        } else if is_multilingual_req {
            // Fail honestly instead of running English `System.Speech` on Hindi/Hinglish audio.
            return Err(SttError::MissingMultilingualModel(Box::new(
                MissingModelDetails {
                    language: language.to_string(),
                    required_model: "ggml-medium.bin or ggml-small.bin (multilingual Whisper)"
                        .to_string(),
                    trusted_source: "https://huggingface.co/ggerganov/whisper.cpp".to_string(),
                    storage_requirement:
                        "488 MB (small) / 1.5 GB (medium) disk, ~2.5 GB RAM/VRAM".to_string(),
                    config_fields:
                        "voice.whisper_cli_path & voice.whisper_model_path (or SON_WHISPER_CLI / SON_WHISPER_MODEL)"
                            .to_string(),
                    reason:
                        "Native whisper-cli.exe and GGML weights are not provisioned locally; refusing to fake Hindi/Hinglish via English recognizer."
                            .to_string(),
                },
            )));
        }

        // Native Windows Speech Recognition only handles installed English cultures (en-IN / en-US).
        if !matches!(lang.as_str(), "" | "en" | "english" | "en-us" | "en-in") {
            return Err(SttError::UnsupportedLanguage(
                language.to_string(),
                Self::provisioning_instructions(),
            ));
        }

        let culture = if lang == "en-in" { "en-IN" } else { "en-US" };
        let script = format!(
            "Add-Type -AssemblyName System.Speech; \
             $c = [System.Globalization.CultureInfo]::new('{}'); \
             $r = New-Object System.Speech.Recognition.SpeechRecognitionEngine($c); \
             $r.LoadGrammar((New-Object System.Speech.Recognition.DictationGrammar)); \
             $r.SetInputToWaveFile('{}'); \
             $chunks = @(); \
             try {{ while (($res = $r.Recognize()) -ne $null) {{ if ($res.Text) {{ $chunks += $res.Text }} }} }} catch {{}}; \
             $r.Dispose(); \
             ($chunks -join ' ').Trim()",
            culture,
            wav_path.display()
        );

        let out = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map_err(|e| SttError::RecognitionFailed(e.to_string()))?;

        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(SttError::RecognitionFailed(err));
        }

        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok(SttResult {
            text,
            engine: format!("windows_speech_{culture}"),
            language: culture.to_string(),
            detected_language: Some(culture.to_string()),
            segments: Vec::new(),
            duration_ms: start.elapsed().as_secs_f64() * 1000.0,
        })
    }
}

fn parse_whisper_json(raw: &str) -> (String, Vec<SttSegment>, Option<String>) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return (String::new(), Vec::new(), None);
    };
    let detected = val
        .get("result")
        .and_then(|r| r.get("language"))
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let mut segments = Vec::new();
    let mut texts = Vec::new();
    if let Some(arr) = val.get("transcription").and_then(|v| v.as_array()) {
        for item in arr {
            let txt = item
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .trim()
                .to_string();
            let start_ms = item
                .get("offsets")
                .and_then(|o| o.get("from"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let end_ms = item
                .get("offsets")
                .and_then(|o| o.get("to"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if !txt.is_empty() {
                texts.push(txt.clone());
                segments.push(SttSegment {
                    start_ms,
                    end_ms,
                    text: txt,
                });
            }
        }
    }
    (texts.join(" "), segments, detected)
}

fn discover_whisper_binary() -> Option<PathBuf> {
    for direct in [
        r"C:\AI\SON\bin\whisper-cli.exe",
        r"C:\AI\SON\bin\whisper.exe",
        r"C:\AI\SON\models\whisper-cli.exe",
        r"C:\AI\bin\whisper-cli.exe",
    ] {
        let p = Path::new(direct);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in ["whisper-cli.exe", "whisper.exe"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn discover_whisper_ggml_model() -> Option<PathBuf> {
    let candidates = [
        r"C:\AI\SON\models\ggml-medium.bin",
        r"C:\AI\SON\models\ggml-small.bin",
        r"C:\AI\SON\models\ggml-base.bin",
        r"C:\AI\SON\models\ggml-large-v3.bin",
        r"C:\AI\models\ggml-medium.bin",
        r"C:\AI\models\ggml-small.bin",
        r"C:\AI\models\ggml-base.bin",
    ];
    for c in candidates {
        let p = Path::new(c);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let cache = PathBuf::from(profile).join(".cache").join("whisper");
        for file in [
            "ggml-medium.bin",
            "ggml-small.bin",
            "ggml-base.bin",
            "ggml-large-v3.bin",
        ] {
            let p = cache.join(file);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}
