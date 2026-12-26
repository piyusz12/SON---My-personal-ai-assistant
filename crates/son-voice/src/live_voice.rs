//! Live voice interruption classification (EN + Hindi/Hinglish), TTS echo suppression,
//! and partial/final utterance staging for SON V7.0.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Immediate voice control command recognized before any LLM invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceInterruptionCommand {
    Stop,
    Pause,
    Cancel,
    Wait,
    TakeControl,
    Resume,
}

/// Normalize input text for phrase matching across English, Hinglish, and Devanagari.
fn normalize_utterance(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.trim().chars() {
        if ch.is_alphanumeric() || ch.is_whitespace() || ('\u{0900}'..='\u{097F}').contains(&ch) || ch == '\'' {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn contains_exact_phrase(normalized: &str, phrase: &str) -> bool {
    normalized == phrase
        || normalized.starts_with(&format!("{phrase} "))
        || normalized.ends_with(&format!(" {phrase}"))
        || normalized.contains(&format!(" {phrase} "))
}

/// Detect immediate voice interruption commands (Stop, Pause, Cancel, Wait, Take Control, Resume)
/// in English, Hinglish, and Hindi Devanagari.
///
/// Matches exact word/phrase boundaries and avoids triggering on unrelated longer words
/// (e.g., `"stopwatch"` or `"nonstop"` will not trigger [`VoiceInterruptionCommand::Stop`]).
pub fn detect_voice_interruption(text: &str) -> Option<VoiceInterruptionCommand> {
    let norm = normalize_utterance(text);
    if norm.is_empty() {
        return None;
    }
    // Keep command classification focused on short control utterances so conversational
    // paragraphs discussing words like "stop" or "pause" are not misclassified.
    let word_count = norm.split_whitespace().count();
    if word_count > 8 {
        return None;
    }

    const TAKE_CONTROL_PHRASES: &[&str] = &[
        "take control",
        "let me do this",
        "let me do it",
        "i will do it",
        "i'll do it",
        "hands off",
        "my turn",
        "chhod do",
        "chod do",
        "main kar lunga",
        "mein kar lunga",
        "छोड़ दो",
        "मैं कर लूंगा",
        "मैं कर लूँगा",
    ];
    if TAKE_CONTROL_PHRASES
        .iter()
        .any(|p| contains_exact_phrase(&norm, p))
    {
        return Some(VoiceInterruptionCommand::TakeControl);
    }

    const CANCEL_PHRASES: &[&str] = &[
        "cancel",
        "cancel that",
        "cancel task",
        "never mind",
        "nevermind",
        "forget it",
        "abort",
        "radd karo",
        "रद्द करो",
        "rehne do",
        "रहने दो",
    ];
    if CANCEL_PHRASES
        .iter()
        .any(|p| contains_exact_phrase(&norm, p))
    {
        return Some(VoiceInterruptionCommand::Cancel);
    }

    const STOP_PHRASES: &[&str] = &[
        "stop",
        "stop now",
        "stop everything",
        "stop it",
        "halt",
        "kill switch",
        "band karo",
        "bas karo",
        "बंद करो",
        "बस करो",
    ];
    if STOP_PHRASES
        .iter()
        .any(|p| contains_exact_phrase(&norm, p))
    {
        return Some(VoiceInterruptionCommand::Stop);
    }

    const PAUSE_PHRASES: &[&str] = &[
        "pause",
        "pause now",
        "hold on",
        "freeze",
        "thoda ruko",
        "थोड़ा रुको",
    ];
    if PAUSE_PHRASES
        .iter()
        .any(|p| contains_exact_phrase(&norm, p))
    {
        return Some(VoiceInterruptionCommand::Pause);
    }

    const WAIT_PHRASES: &[&str] = &[
        "wait",
        "wait a second",
        "wait a moment",
        "one second",
        "one moment",
        "ruk",
        "ruko",
        "ruk jao",
        "ek second",
        "रुक",
        "रुको",
        "रुक जाओ",
    ];
    if WAIT_PHRASES
        .iter()
        .any(|p| contains_exact_phrase(&norm, p))
    {
        return Some(VoiceInterruptionCommand::Wait);
    }

    const RESUME_PHRASES: &[&str] = &[
        "resume",
        "continue",
        "carry on",
        "go ahead",
        "chalao",
        "aage badho",
        "जारी रखो",
        "आगे बढ़ो",
    ];
    if RESUME_PHRASES
        .iter()
        .any(|p| contains_exact_phrase(&norm, p))
    {
        return Some(VoiceInterruptionCommand::Resume);
    }

    None
}

/// Echo-suppression guard reducing self-triggered barge-in while TTS audio plays or decays.
#[derive(Debug, Clone)]
pub struct EchoSuppressionGuard {
    base_vad_threshold: f32,
    active_multiplier: f32,
    cooldown_ms: u64,
    tts_active: bool,
    last_tts_ended_ms: Option<u64>,
}

impl EchoSuppressionGuard {
    pub fn new(base_vad_threshold: f32, active_multiplier: f32, cooldown_ms: u64) -> Self {
        Self {
            base_vad_threshold: base_vad_threshold.max(0.001),
            active_multiplier: active_multiplier.max(1.0),
            cooldown_ms,
            tts_active: false,
            last_tts_ended_ms: None,
        }
    }

    /// Update whether SON TTS playback is currently active.
    pub fn set_tts_active(&mut self, active: bool, now_ms: u64) {
        if self.tts_active && !active {
            self.last_tts_ended_ms = Some(now_ms);
        }
        self.tts_active = active;
    }

    pub fn is_in_guard_window(&self, now_ms: u64) -> bool {
        if self.tts_active {
            return true;
        }
        match self.last_tts_ended_ms {
            Some(ended) => now_ms.saturating_sub(ended) < self.cooldown_ms,
            None => false,
        }
    }

    /// Compute the active RMS threshold (elevated during TTS playback and short decay window).
    pub fn effective_threshold(&self, now_ms: u64) -> f32 {
        if self.is_in_guard_window(now_ms) {
            self.base_vad_threshold * self.active_multiplier
        } else {
            self.base_vad_threshold
        }
    }

    /// Return `true` only when frame energy exceeds the echo-guarded threshold.
    pub fn should_accept_rms(&self, rms: f32, now_ms: u64) -> bool {
        rms >= self.effective_threshold(now_ms)
    }
}

impl Default for EchoSuppressionGuard {
    fn default() -> Self {
        Self::new(0.015, 2.6, 350)
    }
}

/// Lifecycle stage of a live utterance in [`LiveUtteranceTracker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UtteranceStage {
    Partial,
    Finalized,
    IgnoredDuplicate,
}

/// Output returned when staging a partial or final transcript update.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveUtteranceUpdate {
    pub utterance_id: String,
    pub stage: UtteranceStage,
    pub text: String,
    /// Only `true` for non-duplicate, finalized transcripts that are not immediate interruptions.
    pub is_consequential_ready: bool,
    pub interruption: Option<VoiceInterruptionCommand>,
}

/// Tracks partial vs finalized transcripts to prevent premature consequential execution
/// and suppress duplicate final deliveries.
#[derive(Debug, Default)]
pub struct LiveUtteranceTracker {
    active_id: Option<String>,
    last_partial: String,
    last_final_norm: String,
    last_final_ms: Option<u64>,
    dedupe_window_ms: u64,
}

impl LiveUtteranceTracker {
    pub fn new(dedupe_window_ms: u64) -> Self {
        Self {
            active_id: None,
            last_partial: String::new(),
            last_final_norm: String::new(),
            last_final_ms: None,
            dedupe_window_ms,
        }
    }

    /// Stage an interim partial transcript. Never marks `is_consequential_ready = true`.
    pub fn push_partial(&mut self, text: &str) -> LiveUtteranceUpdate {
        let trimmed = text.trim().to_string();
        let id = self
            .active_id
            .get_or_insert_with(|| Uuid::new_v4().to_string())
            .clone();
        self.last_partial = trimmed.clone();
        let interruption = detect_voice_interruption(&trimmed);
        LiveUtteranceUpdate {
            utterance_id: id,
            stage: UtteranceStage::Partial,
            text: trimmed,
            is_consequential_ready: false,
            interruption,
        }
    }

    /// Finalize an utterance and deduplicate identical repeats inside `dedupe_window_ms`.
    pub fn push_final(&mut self, text: &str, now_ms: u64) -> LiveUtteranceUpdate {
        let trimmed = text.trim().to_string();
        let norm = normalize_utterance(&trimmed);
        let id = self
            .active_id
            .take()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        self.last_partial.clear();

        let is_duplicate = !norm.is_empty()
            && norm == self.last_final_norm
            && self
                .last_final_ms
                .map(|prev| now_ms.saturating_sub(prev) < self.dedupe_window_ms)
                .unwrap_or(false);

        if is_duplicate {
            return LiveUtteranceUpdate {
                utterance_id: id,
                stage: UtteranceStage::IgnoredDuplicate,
                text: trimmed,
                is_consequential_ready: false,
                interruption: None,
            };
        }

        let interruption = detect_voice_interruption(&trimmed);
        self.last_final_norm = norm;
        self.last_final_ms = Some(now_ms);

        LiveUtteranceUpdate {
            utterance_id: id,
            stage: UtteranceStage::Finalized,
            text: trimmed,
            is_consequential_ready: !self.last_final_norm.is_empty() && interruption.is_none(),
            interruption,
        }
    }

    pub fn last_partial(&self) -> &str {
        &self.last_partial
    }
}

/// Slice mono PCM samples into bounded overlapping chunks for near-real-time chunked Whisper STT.
///
/// This is explicitly overlapping-chunk near-real-time transcription (not native streaming
/// Whisper encoder decoding). Empty inputs or zero chunk sizes return an empty vector.
pub fn slice_overlapping_chunks(
    samples: &[i16],
    sample_rate_hz: u32,
    chunk_ms: u64,
    overlap_ms: u64,
) -> Vec<Vec<i16>> {
    if samples.is_empty() || sample_rate_hz == 0 || chunk_ms == 0 {
        return Vec::new();
    }
    let sr = sample_rate_hz as u64;
    let chunk_len = ((sr.saturating_mul(chunk_ms)) / 1000).max(1) as usize;
    let raw_overlap = ((sr.saturating_mul(overlap_ms)) / 1000) as usize;
    let overlap_len = raw_overlap.min(chunk_len.saturating_sub(1));
    let step = chunk_len.saturating_sub(overlap_len).max(1);

    let mut out = Vec::new();
    let mut start = 0usize;
    while start < samples.len() {
        let end = (start + chunk_len).min(samples.len());
        out.push(samples[start..end].to_vec());
        if end == samples.len() {
            break;
        }
        start = start.saturating_add(step);
    }
    out
}

/// Reconcile an incoming overlapping STT chunk transcript against the previously emitted text,
/// stripping duplicate boundary words (case/punctuation-insensitive) while preserving Hinglish.
pub fn reconcile_overlapping_transcripts(previous: &str, incoming: &str) -> String {
    let prev = previous.trim();
    let next = incoming.trim();
    if prev.is_empty() {
        return next.to_string();
    }
    if next.is_empty() {
        return prev.to_string();
    }
    let prev_words: Vec<&str> = prev.split_whitespace().collect();
    let next_words: Vec<&str> = next.split_whitespace().collect();

    let norm_tok = |w: &str| -> String {
        w.chars()
            .filter(|c| c.is_alphanumeric() || ('\u{0900}'..='\u{097F}').contains(c))
            .flat_map(|c| c.to_lowercase())
            .collect()
    };

    let max_k = prev_words.len().min(next_words.len()).min(12);
    let mut best_overlap = 0usize;
    for k in (1..=max_k).rev() {
        let p_slice = &prev_words[prev_words.len() - k..];
        let n_slice = &next_words[..k];
        if p_slice
            .iter()
            .zip(n_slice.iter())
            .all(|(a, b)| norm_tok(a) == norm_tok(b) && !norm_tok(a).is_empty())
        {
            best_overlap = k;
            break;
        }
    }

    if best_overlap == next_words.len() {
        return prev.to_string();
    }
    if best_overlap == 0 {
        return format!("{prev} {next}");
    }
    let tail = next_words[best_overlap..].join(" ");
    format!("{prev} {tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interruption_classifier_handles_english_hinglish_hindi_and_avoids_false_positives() {
        assert_eq!(detect_voice_interruption("Stop!"), Some(VoiceInterruptionCommand::Stop));
        assert_eq!(detect_voice_interruption("band karo"), Some(VoiceInterruptionCommand::Stop));
        assert_eq!(detect_voice_interruption("बंद करो"), Some(VoiceInterruptionCommand::Stop));
        assert_eq!(detect_voice_interruption("ruko"), Some(VoiceInterruptionCommand::Wait));
        assert_eq!(detect_voice_interruption("रुको"), Some(VoiceInterruptionCommand::Wait));
        assert_eq!(detect_voice_interruption("Pause now"), Some(VoiceInterruptionCommand::Pause));
        assert_eq!(
            detect_voice_interruption("Let me do this"),
            Some(VoiceInterruptionCommand::TakeControl)
        );
        assert_eq!(detect_voice_interruption("cancel that"), Some(VoiceInterruptionCommand::Cancel));
        assert_eq!(detect_voice_interruption("aage badho"), Some(VoiceInterruptionCommand::Resume));

        assert_eq!(detect_voice_interruption("open the stopwatch app"), None);
        assert_eq!(
            detect_voice_interruption(
                "Please carefully read this entire paragraph about how to stop wasting memory in Rust applications today"
            ),
            None
        );
    }

    #[test]
    fn echo_suppression_raises_threshold_during_tts_and_cooldown() {
        let mut guard = EchoSuppressionGuard::new(0.02, 2.5, 400);
        assert!(guard.should_accept_rms(0.025, 0));

        guard.set_tts_active(true, 100);
        assert!(!guard.should_accept_rms(0.025, 150));
        assert!(guard.should_accept_rms(0.06, 150));

        guard.set_tts_active(false, 200);
        assert!(!guard.should_accept_rms(0.025, 500));
        assert!(guard.should_accept_rms(0.025, 650));
    }

    #[test]
    fn utterance_tracker_never_executes_partials_and_dedupes_finals() {
        let mut tracker = LiveUtteranceTracker::new(1500);
        let p = tracker.push_partial("open notepad and");
        assert!(!p.is_consequential_ready);
        assert_eq!(p.stage, UtteranceStage::Partial);

        let f1 = tracker.push_final("open notepad and type hello", 1000);
        assert_eq!(f1.utterance_id, p.utterance_id);
        assert!(f1.is_consequential_ready);

        let f2 = tracker.push_final("open notepad and type hello", 1500);
        assert_eq!(f2.stage, UtteranceStage::IgnoredDuplicate);
        assert!(!f2.is_consequential_ready);
    }

    #[test]
    fn overlapping_chunk_slicer_and_reconciler_dedupe_boundaries() {
        // 16 kHz, 750 ms chunks = 12,000 samples, 150 ms overlap = 2,400 samples, step = 9,600.
        let samples: Vec<i16> = (0..24_000).map(|i| (i % 100) as i16).collect();
        let chunks = slice_overlapping_chunks(&samples, 16_000, 750, 150);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].len(), 12_000);
        assert_eq!(chunks[1].len(), 12_000);
        assert_eq!(&chunks[0][9_600..12_000], &chunks[1][..2_400]);

        let merged = reconcile_overlapping_transcripts(
            "Check what error is showing on",
            "is showing on Visual Studio Code",
        );
        assert_eq!(merged, "Check what error is showing on Visual Studio Code");

        let hi_merged = reconcile_overlapping_transcripts(
            "screen pe kya dikh raha",
            "dikh raha hai bhai",
        );
        assert_eq!(hi_merged, "screen pe kya dikh raha hai bhai");

        let exact_dup = reconcile_overlapping_transcripts("Band karo", "band karo!");
        assert_eq!(exact_dup, "Band karo");
    }
}
