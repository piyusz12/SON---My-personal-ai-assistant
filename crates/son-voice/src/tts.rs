//! Offline Text-to-Speech engine using Piper ONNX with Windows SAPI fallback.
//!
//! Invokes `piper.exe` via piped stdin/stdout raw PCM when provisioned, or falls
//! back to Windows `System.Speech.Synthesis.SpeechSynthesizer` (via windowless
//! PowerShell) to generate PCM played through `cpal` WASAPI with barge-in support.

use crate::audio::{encode_wav_pcm16_mono, play_pcm_i16_interruptible_on_device};
use serde::{Deserialize, Serialize};
use std::io::Write;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use thiserror::Error;

const SAPI_VOICE_CACHE_TTL: Duration = Duration::from_secs(60);
type SapiVoiceCache = Mutex<Option<(Instant, Vec<String>)>>;
static SAPI_VOICE_CACHE: LazyLock<SapiVoiceCache> = LazyLock::new(|| Mutex::new(None));

// Suppress transient console window creation when invoking PowerShell for SAPI synthesis/discovery.
#[cfg(windows)]
const CREATE_NO_WINDOW_FLAG: u32 = 0x08000000;

/// Errors returned by TTS text synthesis or WASAPI audio playback.
#[derive(Debug, Error)]
pub enum TtsError {
    #[error("No TTS voice installed for language '{0}': {1}")]
    UnsupportedVoice(String, String),

    #[error("TTS synthesis failed: {0}")]
    SynthesisFailed(String),

    #[error("Audio playback failed: {0}")]
    PlaybackFailed(String),
}

/// Identifies which local TTS backend produced a synthesized audio buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TtsBackendUsed {
    PiperOnnx,
    WindowsSapi,
}

/// In-memory mono 16-bit PCM audio produced by Piper ONNX or Windows SAPI.
#[derive(Debug, Clone)]
pub struct SynthesizedAudio {
    pub pcm_i16: Vec<i16>,
    pub sample_rate_hz: u32,
    pub backend: TtsBackendUsed,
}

/// Offline neural Piper TTS (`piper.exe` + `.onnx`) with automatic Windows SAPI fallback
/// streaming directly to `cpal` WASAPI output with instant interruptible barge-in cancellation.
#[derive(Debug, Clone)]
pub struct LocalTtsEngine {
    pub piper_exe: Option<PathBuf>,
    pub piper_model: Option<PathBuf>,
    pub piper_sample_rate: u32,
}

impl LocalTtsEngine {
    /// Locate `piper.exe` and `.onnx` voice weights from explicit paths or standard install locations.
    pub fn discover(
        configured_exe: Option<&Path>,
        configured_model: Option<&Path>,
        sample_rate: u32,
    ) -> Self {
        let piper_exe = configured_exe
            .filter(|p| p.is_file())
            .map(ToOwned::to_owned)
            .or_else(find_piper_binary);

        let piper_model = configured_model
            .filter(|p| p.is_file())
            .map(ToOwned::to_owned)
            .or_else(find_default_piper_model);

        Self {
            piper_exe,
            piper_model,
            piper_sample_rate: sample_rate.max(8000),
        }
    }

    /// Synthesize sanitized `text` into mono PCM via Piper ONNX, falling back to Windows SAPI.
    pub fn synthesize(&self, text: &str) -> Result<SynthesizedAudio, TtsError> {
        let clean = sanitize_tts_text(text);
        if clean.is_empty() {
            return Ok(SynthesizedAudio {
                pcm_i16: Vec::new(),
                sample_rate_hz: self.piper_sample_rate,
                backend: TtsBackendUsed::PiperOnnx,
            });
        }

        if let (Some(exe), Some(model)) = (&self.piper_exe, &self.piper_model) {
            if let Ok(pcm) = synthesize_with_piper_raw(exe, model, &clean) {
                if !pcm.is_empty() {
                    return Ok(SynthesizedAudio {
                        pcm_i16: pcm,
                        sample_rate_hz: self.piper_sample_rate,
                        backend: TtsBackendUsed::PiperOnnx,
                    });
                }
            }
        }

        synthesize_with_windows_sapi_pcm(&clean)
    }

    /// Synthesize `text` and wrap the resulting PCM in an in-memory RIFF/WAVE container.
    pub fn synthesize_wav_bytes(&self, text: &str) -> Result<(Vec<u8>, TtsBackendUsed), TtsError> {
        let synth = self.synthesize(text)?;
        let wav = encode_wav_pcm16_mono(&synth.pcm_i16, synth.sample_rate_hz);
        Ok((wav, synth.backend))
    }

    /// Synthesize and play `text` on the default output device, stopping early if `cancel_flag` is set.
    pub fn speak_interruptible(
        &self,
        text: &str,
        cancel_flag: &AtomicBool,
    ) -> Result<(TtsBackendUsed, bool), TtsError> {
        self.speak_interruptible_on_device(text, None, cancel_flag)
    }

    /// Synthesize and play `text` on an optional named output device with barge-in cancellation.
    pub fn speak_interruptible_on_device(
        &self,
        text: &str,
        output_device: Option<&str>,
        cancel_flag: &AtomicBool,
    ) -> Result<(TtsBackendUsed, bool), TtsError> {
        let synth = self.synthesize(text)?;
        if synth.pcm_i16.is_empty() {
            return Ok((synth.backend, false));
        }
        let cancelled = play_pcm_i16_interruptible_on_device(
            output_device,
            &synth.pcm_i16,
            synth.sample_rate_hz,
            cancel_flag,
        )
        .map_err(|e| TtsError::PlaybackFailed(e.to_string()))?;
        Ok((synth.backend, cancelled))
    }

    /// Validate that a matching voice exists for `language` (e.g., `hi-IN`) before synthesizing.
    pub fn synthesize_for_language(
        &self,
        text: &str,
        language: &str,
    ) -> Result<SynthesizedAudio, TtsError> {
        let lang = language.trim().to_ascii_lowercase();
        if matches!(lang.as_str(), "hi" | "hindi") {
            let has_hindi_piper = self
                .piper_model
                .as_ref()
                .map(|p| {
                    p.display()
                        .to_string()
                        .to_ascii_lowercase()
                        .contains("hi_in")
                })
                .unwrap_or(false);
            let has_hindi_sapi = Self::list_sapi_voices().iter().any(|v| {
                v.to_ascii_lowercase().contains("hi-in") || v.to_ascii_lowercase().contains("hindi")
            });
            if !has_hindi_piper && !has_hindi_sapi {
                return Err(TtsError::UnsupportedVoice(
                    language.to_string(),
                    "No hi-IN Piper model (e.g., hi_IN-rohan-medium.onnx) or Windows Hindi SAPI voice is installed."
                        .to_string(),
                ));
            }
        }
        self.synthesize(text)
    }

    /// Enumerate installed Windows SAPI voice cultures and names (cached 60s TTL).
    pub fn list_sapi_voices() -> Vec<String> {
        if let Ok(guard) = SAPI_VOICE_CACHE.lock() {
            if let Some((ts, ref cached)) = *guard {
                if ts.elapsed() < SAPI_VOICE_CACHE_TTL {
                    return cached.clone();
                }
            }
        }
        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Add-Type -AssemblyName System.Speech; $s=New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.GetInstalledVoices() | ForEach-Object { \"$($_.VoiceInfo.Culture.Name)|$($_.VoiceInfo.Name)\" }; $s.Dispose()",
        ]);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW_FLAG);
        let out = cmd.output();
        let Ok(o) = out else {
            return Vec::new();
        };
        if !o.status.success() {
            return Vec::new();
        }
        let voices: Vec<String> = String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        if let Ok(mut guard) = SAPI_VOICE_CACHE.lock() {
            *guard = Some((Instant::now(), voices.clone()));
        }
        voices
    }
}

// Strip control characters and bound utterance length before passing text to external TTS tools.
fn sanitize_tts_text(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .take(1200)
        .collect::<String>()
        .trim()
        .to_string()
}

fn synthesize_with_piper_raw(exe: &Path, model: &Path, text: &str) -> Result<Vec<i16>, TtsError> {
    let mut child = Command::new(exe)
        .args(["--model", &model.display().to_string(), "--output-raw"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| TtsError::SynthesisFailed(e.to_string()))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
        let _ = stdin.write_all(b"\n");
    }

    let out = child
        .wait_with_output()
        .map_err(|e| TtsError::SynthesisFailed(e.to_string()))?;
    if !out.status.success() {
        return Err(TtsError::SynthesisFailed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }

    let mut pcm = Vec::with_capacity(out.stdout.len() / 2);
    for pair in out.stdout.as_chunks::<2>().0 {
        pcm.push(i16::from_le_bytes(*pair));
    }
    Ok(pcm)
}

fn synthesize_with_windows_sapi_pcm(text: &str) -> Result<SynthesizedAudio, TtsError> {
    let tmp = std::env::temp_dir().join(format!("son_sapi_{}.wav", uuid::Uuid::new_v4().simple()));
    let safe_msg = text.replace(['\'', '"'], " ");
    let script = format!(
        "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.SetOutputToWaveFile('{}'); $s.Speak('{}'); $s.Dispose()",
        tmp.display(),
        safe_msg
    );
    let status = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .status()
        .map_err(|e| TtsError::SynthesisFailed(e.to_string()))?;
    let wav_res = std::fs::read(&tmp);
    let _ = std::fs::remove_file(&tmp);

    if !status.success() {
        return Err(TtsError::SynthesisFailed(
            "Windows SpeechSynthesizer exited non-zero".to_string(),
        ));
    }
    let wav = wav_res.map_err(|e| TtsError::SynthesisFailed(e.to_string()))?;
    let (pcm_i16, sample_rate_hz) = parse_pcm16_wav(&wav)?;
    Ok(SynthesizedAudio {
        pcm_i16,
        sample_rate_hz,
        backend: TtsBackendUsed::WindowsSapi,
    })
}

fn parse_pcm16_wav(bytes: &[u8]) -> Result<(Vec<i16>, u32), TtsError> {
    if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(TtsError::SynthesisFailed("Invalid WAV header".to_string()));
    }
    let sr = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]).max(8000);
    // SAPI may write metadata subchunks (e.g., `LIST`) before `data`, so scan chunks rather than assuming offset 44.
    // Scan subchunks for `data`
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        pos += 8;
        if id == b"data" {
            let end = (pos + size).min(bytes.len());
            let mut pcm = Vec::with_capacity((end - pos) / 2);
            for pair in bytes[pos..end].as_chunks::<2>().0 {
                pcm.push(i16::from_le_bytes(*pair));
            }
            return Ok((pcm, sr));
        }
        pos += size;
    }
    Err(TtsError::SynthesisFailed(
        "WAV data chunk missing".to_string(),
    ))
}

fn find_piper_binary() -> Option<PathBuf> {
    if let Ok(appdata) = std::env::var("APPDATA") {
        let p = PathBuf::from(appdata)
            .join("Python")
            .join("Python313")
            .join("Scripts")
            .join("piper.exe");
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("piper.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_default_piper_model() -> Option<PathBuf> {
    for candidate in [
        r"C:\AI\en_US-lessac-medium.onnx",
        r"C:\AI\SON\models\en_US-lessac-medium.onnx",
    ] {
        let p = Path::new(candidate);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::LocalTtsEngine;
    use std::time::Instant;

    #[test]
    fn sapi_voice_listing_uses_cache_after_first_call() {
        let _warm = LocalTtsEngine::list_sapi_voices();
        let t0 = Instant::now();
        let cached = LocalTtsEngine::list_sapi_voices();
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(
            elapsed_ms < 5.0,
            "Cached SAPI voice enumeration should return instantaneously (<5ms), took {elapsed_ms:.2}ms"
        );
        let _ = cached;
    }
}
