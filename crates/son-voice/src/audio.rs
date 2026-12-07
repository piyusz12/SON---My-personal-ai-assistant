//! WASAPI audio device enumeration, stream recovery, capture, and interruptible playback.
//!
//! Uses `cpal` on Windows WASAPI to list endpoints (with a 10s cache to avoid
//! redundant COM device polling), record VAD-endpointed microphone utterances,
//! resample mono `i16` streams to 16 kHz for STT, and stream interruptible TTS audio.

use crate::vad::{EnergyVad, VadDecision};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use thiserror::Error;

const AUDIO_DEVICE_CACHE_TTL: Duration = Duration::from_secs(10);
const MAX_RECORDED_AUDIO_SECS: usize = 60;

type AudioDeviceCache = Mutex<Option<(Instant, Vec<AudioDeviceSummary>)>>;

static AUDIO_DEVICE_CACHE: LazyLock<AudioDeviceCache> = LazyLock::new(|| Mutex::new(None));

/// Result of forcing a WASAPI endpoint cache refresh and re-enumeration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AudioRecoveryReport {
    pub input_count: usize,
    pub output_count: usize,
    pub recovered: bool,
}

/// Clear the cached WASAPI endpoint list so the next query re-scans hardware devices.
pub fn invalidate_audio_device_cache() {
    if let Ok(mut guard) = AUDIO_DEVICE_CACHE.lock() {
        *guard = None;
    }
}

/// Re-initialize WASAPI endpoint cache cleanly without restarting the backend.
pub fn recover_audio_devices() -> Result<AudioRecoveryReport, AudioError> {
    invalidate_audio_device_cache();
    let devices = list_audio_devices()?;
    let input_count = devices.iter().filter(|d| d.is_input).count();
    let output_count = devices.iter().filter(|d| d.is_output).count();
    Ok(AudioRecoveryReport {
        input_count,
        output_count,
        recovered: input_count > 0 || output_count > 0,
    })
}

/// Errors produced by WASAPI host discovery or `cpal` stream setup/playback.
#[derive(Debug, Error)]
pub enum AudioError {
    #[error("No audio host or device available: {0}")]
    HostUnavailable(String),

    #[error("Audio stream error: {0}")]
    StreamError(String),
}

/// Summary of a discovered Windows audio input or output endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDeviceSummary {
    pub name: String,
    pub is_input: bool,
    pub is_output: bool,
    pub is_default: bool,
}

/// Enumerate WASAPI audio input and output endpoints using `cpal` (cached 10s TTL to reduce idle COM polling).
pub fn list_audio_devices() -> Result<Vec<AudioDeviceSummary>, AudioError> {
    if let Ok(guard) = AUDIO_DEVICE_CACHE.lock() {
        if let Some((ts, ref cached)) = *guard {
            if ts.elapsed() < AUDIO_DEVICE_CACHE_TTL {
                return Ok(cached.clone());
            }
        }
    }

    let host = cpal::default_host();
    let default_in = host
        .default_input_device()
        .and_then(|d| d.description().ok())
        .map(|desc| desc.name().to_string());
    let default_out = host
        .default_output_device()
        .and_then(|d| d.description().ok())
        .map(|desc| desc.name().to_string());

    let mut devices = Vec::new();
    if let Ok(ins) = host.input_devices() {
        for dev in ins {
            if let Ok(desc) = dev.description() {
                let name = desc.name().to_string();
                devices.push(AudioDeviceSummary {
                    is_default: default_in.as_deref() == Some(name.as_str()),
                    name,
                    is_input: true,
                    is_output: false,
                });
            }
        }
    }
    if let Ok(outs) = host.output_devices() {
        for dev in outs {
            if let Ok(desc) = dev.description() {
                let name = desc.name().to_string();
                devices.push(AudioDeviceSummary {
                    is_default: default_out.as_deref() == Some(name.as_str()),
                    name,
                    is_input: false,
                    is_output: true,
                });
            }
        }
    }
    if let Ok(mut guard) = AUDIO_DEVICE_CACHE.lock() {
        *guard = Some((Instant::now(), devices.clone()));
    }
    Ok(devices)
}

/// Resample mono i16 samples linearly to 16,000 Hz for STT engines.
pub fn resample_i16_mono(samples: &[i16], src_rate: u32, dst_rate: u32) -> Vec<i16> {
    if src_rate == dst_rate || samples.is_empty() || src_rate == 0 {
        return samples.to_vec();
    }
    let out_len =
        ((samples.len() as u64 * u64::from(dst_rate)) / u64::from(src_rate)).max(1) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = (i as f64) * (f64::from(src_rate) / f64::from(dst_rate));
        let idx0 = (src_pos.floor() as usize).min(samples.len() - 1);
        let idx1 = (idx0 + 1).min(samples.len() - 1);
        let frac = src_pos - (idx0 as f64);
        let s0 = f64::from(samples[idx0]);
        let s1 = f64::from(samples[idx1]);
        out.push(
            (s0 + (s1 - s0) * frac)
                .round()
                .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16,
        );
    }
    out
}

/// Encode 16-bit PCM mono samples into standard RIFF/WAVE bytes in memory.
pub fn encode_wav_pcm16_mono(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * 2;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits/sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

/// Record microphone utterance using `cpal` WASAPI input + `EnergyVad` endpointing + cancellation,
/// recovering gracefully to default microphone if a preferred input device is unavailable/disconnected.
pub fn record_utterance_pcm_i16(
    max_duration: Duration,
    silence_after_speech: Duration,
    rms_threshold: f32,
    stop_flag: &AtomicBool,
) -> Result<(Vec<i16>, u32), AudioError> {
    record_utterance_pcm_i16_on_device(
        None,
        max_duration,
        silence_after_speech,
        rms_threshold,
        stop_flag,
    )
}

/// Record microphone audio from an optional preferred device with fallback to the system default.
pub fn record_utterance_pcm_i16_on_device(
    preferred_device: Option<&str>,
    max_duration: Duration,
    silence_after_speech: Duration,
    rms_threshold: f32,
    stop_flag: &AtomicBool,
) -> Result<(Vec<i16>, u32), AudioError> {
    let host = cpal::default_host();
    // Match preferred device case-insensitively; if unplugged or missing, fall back
    // seamlessly to the default WASAPI input endpoint for stream recovery.
    let device = preferred_device
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .and_then(|target| {
            host.input_devices().ok().and_then(|mut devs| {
                devs.find(|d| {
                    d.description()
                        .map(|desc| desc.name().eq_ignore_ascii_case(target))
                        .unwrap_or(false)
                })
            })
        })
        .or_else(|| host.default_input_device())
        .ok_or_else(|| AudioError::HostUnavailable("No default input microphone".to_string()))?;
    let supported = device
        .default_input_config()
        .map_err(|e| AudioError::HostUnavailable(e.to_string()))?;
    let sample_rate = supported.sample_rate();
    let channels = supported.channels().max(1) as usize;
    let sample_fmt = supported.sample_format();
    let cfg = supported.config();

    // Cap buffered audio at 60 seconds to prevent unbounded memory growth if silence never triggers.
    let max_samples = (sample_rate as usize).saturating_mul(MAX_RECORDED_AUDIO_SECS);
    let buf = Arc::new(Mutex::new(Vec::<i16>::with_capacity(
        sample_rate as usize * 4,
    )));
    let buf_writer = Arc::clone(&buf);

    let err_fn = |err| {
        let _ = err;
    };

    let stream = match sample_fmt {
        SampleFormat::F32 => device.build_input_stream(
            cfg,
            move |data: &[f32], _| {
                if let Ok(mut guard) = buf_writer.lock() {
                    if guard.len() >= max_samples {
                        return;
                    }
                    for frame in data.chunks(channels) {
                        if guard.len() >= max_samples {
                            break;
                        }
                        // Downmix multi-channel WASAPI frames to mono i16 in the audio callback.
                        let sum: f32 = frame.iter().copied().sum();
                        let mono = (sum / channels as f32).clamp(-1.0, 1.0);
                        guard.push((mono * f32::from(i16::MAX)) as i16);
                    }
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            cfg,
            move |data: &[i16], _| {
                if let Ok(mut guard) = buf_writer.lock() {
                    if guard.len() >= max_samples {
                        return;
                    }
                    for frame in data.chunks(channels) {
                        if guard.len() >= max_samples {
                            break;
                        }
                        let sum: i32 = frame.iter().map(|&s| i32::from(s)).sum();
                        guard.push((sum / channels as i32) as i16);
                    }
                }
            },
            err_fn,
            None,
        ),
        _ => {
            return Err(AudioError::StreamError(format!(
                "Unsupported microphone sample format: {sample_fmt:?}"
            )));
        }
    }
    .map_err(|e| AudioError::StreamError(e.to_string()))?;

    stream
        .play()
        .map_err(|e| AudioError::StreamError(e.to_string()))?;

    let started = Instant::now();
    let mut vad = EnergyVad::new(rms_threshold, 2);
    let mut heard_speech = false;
    let mut last_speech = Instant::now();
    let mut scanned = 0usize;

    // Poll newly captured 320-sample (~20ms at 16 kHz) chunks through EnergyVad for endpointing.
    while started.elapsed() < max_duration && !stop_flag.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(40));
        if let Ok(guard) = buf.lock() {
            while scanned + 320 <= guard.len() {
                let (dec, _) = vad.process_pcm_i16(&guard[scanned..scanned + 320]);
                scanned += 320;
                if dec == VadDecision::Speech {
                    heard_speech = true;
                    last_speech = Instant::now();
                }
            }
        }
        if heard_speech && last_speech.elapsed() >= silence_after_speech {
            break;
        }
    }

    // Drop the WASAPI input stream before cloning the buffer so the hardware callback stops writing.
    drop(stream);
    let raw = buf.lock().map(|g| g.clone()).unwrap_or_default();
    let resampled = resample_i16_mono(&raw, sample_rate, 16_000);
    Ok((resampled, 16_000))
}

/// Play mono i16 PCM audio natively through `cpal` WASAPI output with instant barge-in cancellation.
pub fn play_pcm_i16_interruptible(
    samples: &[i16],
    sample_rate: u32,
    cancel_flag: &AtomicBool,
) -> Result<bool, AudioError> {
    play_pcm_i16_interruptible_on_device(None, samples, sample_rate, cancel_flag)
}

/// Play mono i16 PCM audio on an optional preferred output device, returning `true` if interrupted.
pub fn play_pcm_i16_interruptible_on_device(
    preferred_device: Option<&str>,
    samples: &[i16],
    sample_rate: u32,
    cancel_flag: &AtomicBool,
) -> Result<bool, AudioError> {
    if samples.is_empty() {
        return Ok(false);
    }
    let host = cpal::default_host();
    // Attempt preferred speaker/headset lookup first and recover to default output if absent.
    let device = preferred_device
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .and_then(|target| {
            host.output_devices().ok().and_then(|mut devs| {
                devs.find(|d| {
                    d.description()
                        .map(|desc| desc.name().eq_ignore_ascii_case(target))
                        .unwrap_or(false)
                })
            })
        })
        .or_else(|| host.default_output_device())
        .ok_or_else(|| AudioError::HostUnavailable("No default audio output".to_string()))?;
    let supported = device
        .default_output_config()
        .map_err(|e| AudioError::HostUnavailable(e.to_string()))?;
    let out_rate = supported.sample_rate();
    let channels = supported.channels().max(1) as usize;
    let sample_fmt = supported.sample_format();
    let cfg = supported.config();

    // Resample to the WASAPI endpoint's native rate and share via lock-free atomic cursor.
    let prepared = resample_i16_mono(samples, sample_rate, out_rate);
    let total_len = prepared.len();
    let shared = Arc::new(prepared);
    let cursor = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));

    let s_ref = Arc::clone(&shared);
    let c_ref = Arc::clone(&cursor);
    let d_ref = Arc::clone(&done);

    let err_fn = |err| {
        let _ = err;
    };

    let stream = match sample_fmt {
        SampleFormat::F32 => device.build_output_stream(
            cfg,
            move |out: &mut [f32], _| {
                let mut pos = c_ref.load(Ordering::Relaxed);
                for frame in out.chunks_mut(channels) {
                    let v = if pos < s_ref.len() {
                        let sample = f32::from(s_ref[pos]) / f32::from(i16::MAX);
                        pos += 1;
                        sample
                    } else {
                        d_ref.store(true, Ordering::Release);
                        0.0
                    };
                    // Duplicate the mono sample across all output channels (e.g., stereo L/R).
                    for ch in frame {
                        *ch = v;
                    }
                }
                c_ref.store(pos, Ordering::Relaxed);
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_output_stream(
            cfg,
            move |out: &mut [i16], _| {
                let mut pos = c_ref.load(Ordering::Relaxed);
                for frame in out.chunks_mut(channels) {
                    let v = if pos < s_ref.len() {
                        let sample = s_ref[pos];
                        pos += 1;
                        sample
                    } else {
                        d_ref.store(true, Ordering::Release);
                        0
                    };
                    // Duplicate the mono sample across all output channels (e.g., stereo L/R).
                    for ch in frame {
                        *ch = v;
                    }
                }
                c_ref.store(pos, Ordering::Relaxed);
            },
            err_fn,
            None,
        ),
        _ => {
            return Err(AudioError::StreamError(format!(
                "Unsupported output format: {sample_fmt:?}"
            )));
        }
    }
    .map_err(|e| AudioError::StreamError(e.to_string()))?;

    stream
        .play()
        .map_err(|e| AudioError::StreamError(e.to_string()))?;

    // Bound wait by expected playback duration + 250ms slack so stalled audio drivers cannot hang.
    let expected_ms = ((total_len as u64 * 1000) / u64::from(out_rate.max(1))) + 250;
    let started = Instant::now();
    let mut cancelled = false;
    while !done.load(Ordering::Acquire) && started.elapsed() < Duration::from_millis(expected_ms) {
        if cancel_flag.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(stream);
    Ok(cancelled)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn caches_audio_device_enumeration_within_ttl() {
        invalidate_audio_device_cache();
        let first = list_audio_devices().unwrap();
        let second = list_audio_devices().unwrap();
        let keys_first: Vec<(&str, bool, bool)> = first
            .iter()
            .map(|d| (d.name.as_str(), d.is_input, d.is_output))
            .collect();
        let keys_second: Vec<(&str, bool, bool)> = second
            .iter()
            .map(|d| (d.name.as_str(), d.is_input, d.is_output))
            .collect();
        assert_eq!(keys_first, keys_second);
        invalidate_audio_device_cache();
    }
}
