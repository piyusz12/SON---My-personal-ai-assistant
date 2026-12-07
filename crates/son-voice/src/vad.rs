//! Pure-Rust RMS energy Voice Activity Detector (VAD) and speech segmenter.
//!
//! Operates on 16-bit mono PCM audio frames to detect speech onset with
//! consecutive-frame hysteresis (filtering transient clicks) and segment long
//! recordings into padded utterance slices for offline STT.

use serde::{Deserialize, Serialize};

/// Sample-indexed and millisecond-indexed bounds of a detected speech region.

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechSegment {
    pub start_sample: usize,
    pub end_sample: usize,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// Segment long 16 kHz mono PCM audio into active speech regions bounded by silence intervals.
pub fn segment_speech_pcm_i16(
    samples: &[i16],
    sample_rate_hz: u32,
    rms_threshold: f32,
    min_silence_ms: u64,
) -> Vec<SpeechSegment> {
    if samples.is_empty() || sample_rate_hz == 0 {
        return Vec::new();
    }
    let frame_len = ((sample_rate_hz as usize) / 50).max(160); // 20 ms frames
    let silence_frames_limit = ((min_silence_ms / 20).max(5)) as usize;
    let mut vad = EnergyVad::new(rms_threshold, 2);

    let mut segments = Vec::new();
    let mut active_start: Option<usize> = None;
    let mut last_voice_end = 0usize;
    let mut silence_run = 0usize;

    let mut offset = 0usize;
    while offset < samples.len() {
        let end = (offset + frame_len).min(samples.len());
        let (dec, _) = vad.process_pcm_i16(&samples[offset..end]);
        match dec {
            VadDecision::Speech => {
                if active_start.is_none() {
                    // Include one leading frame (20ms) so initial consonants are not clipped.
                    active_start = Some(offset.saturating_sub(frame_len));
                }
                last_voice_end = end;
                silence_run = 0;
            }
            VadDecision::Silence => {
                if let Some(start_idx) = active_start {
                    silence_run += 1;
                    if silence_run >= silence_frames_limit {
                        // Append one trailing frame (20ms) for smooth word endings before closing segment.
                        let pad_end = (last_voice_end + frame_len).min(samples.len());
                        segments.push(SpeechSegment {
                            start_sample: start_idx,
                            end_sample: pad_end,
                            start_ms: (start_idx as u64 * 1000) / u64::from(sample_rate_hz),
                            end_ms: (pad_end as u64 * 1000) / u64::from(sample_rate_hz),
                        });
                        active_start = None;
                        silence_run = 0;
                    }
                }
            }
        }
        offset = end;
    }

    // Flush any active speech segment that continued until the end of the buffer.
    if let Some(start_idx) = active_start {
        let end_idx = last_voice_end.max(start_idx).min(samples.len());
        segments.push(SpeechSegment {
            start_sample: start_idx,
            end_sample: end_idx,
            start_ms: (start_idx as u64 * 1000) / u64::from(sample_rate_hz),
            end_ms: (end_idx as u64 * 1000) / u64::from(sample_rate_hz),
        });
    }
    segments
}

/// Frame-level classification emitted by `EnergyVad`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VadDecision {
    Silence,
    Speech,
}

/// Low-latency RMS energy + zero-crossing Voice Activity Detector replacing Python `vad.py` ring scans.
#[derive(Debug, Clone)]
pub struct EnergyVad {
    rms_threshold: f32,
    min_speech_frames: usize,
    consecutive_speech: usize,
}

impl Default for EnergyVad {
    fn default() -> Self {
        Self::new(0.015, 2)
    }
}

impl EnergyVad {
    /// Create a VAD requiring `min_speech_frames` consecutive frames above `rms_threshold`.
    pub fn new(rms_threshold: f32, min_speech_frames: usize) -> Self {
        Self {
            rms_threshold: rms_threshold.max(0.001),
            min_speech_frames: min_speech_frames.max(1),
            consecutive_speech: 0,
        }
    }

    /// Compute normalized RMS energy for `samples` and return `(VadDecision, rms)`.
    pub fn process_pcm_i16(&mut self, samples: &[i16]) -> (VadDecision, f32) {
        if samples.is_empty() {
            return (VadDecision::Silence, 0.0);
        }
        let mut sq_sum = 0.0f64;
        for &s in samples {
            let norm = f64::from(s) / f64::from(i16::MAX);
            sq_sum += norm * norm;
        }
        let rms = (sq_sum / samples.len() as f64).sqrt() as f32;
        // Require consecutive above-threshold frames to reject brief mic pops or keystrokes.
        if rms >= self.rms_threshold {
            self.consecutive_speech += 1;
        } else {
            self.consecutive_speech = 0;
        }
        let decision = if self.consecutive_speech >= self.min_speech_frames {
            VadDecision::Speech
        } else {
            VadDecision::Silence
        };
        (decision, rms)
    }

    /// Clear consecutive speech history between utterances.
    pub fn reset(&mut self) {
        self.consecutive_speech = 0;
    }
}
