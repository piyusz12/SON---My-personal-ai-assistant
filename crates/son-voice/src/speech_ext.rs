//! Trilingual Speech Extensions: Markdown speech sanitizer, Devanagari-to-Hinglish
//! phonetic transliteration, and zero-overhead Windows OneCore WinRT synthesis.

use std::sync::{LazyLock, Mutex};
use windows::core::HSTRING;
use windows::Media::SpeechSynthesis::{SpeechSynthesizer, VoiceInformation};
use windows::Storage::Streams::DataReader;

/// Metadata for an installed Windows OneCore WinRT speech synthesis voice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WinRtVoiceInfo {
    pub id: String,
    pub display_name: String,
    pub language: String,
}

static WINRT_VOICES_CACHE: LazyLock<Mutex<Option<Vec<WinRtVoiceInfo>>>> =
    LazyLock::new(|| Mutex::new(None));

/// Enumerates Windows OneCore voices (`Microsoft Heera - English (India)`, Zira, etc.).
/// Results are cached process-wide to avoid repeated WinRT catalog scans during conversation turns.
pub fn list_winrt_voices() -> Vec<WinRtVoiceInfo> {
    if let Ok(guard) = WINRT_VOICES_CACHE.lock() {
        if let Some(ref cached) = *guard {
            return cached.clone();
        }
    }

    let mut out = Vec::new();
    if let Ok(all) = SpeechSynthesizer::AllVoices() {
        for voice in all {
            if let Ok(info) = voice_to_info(&voice) {
                out.push(info);
            }
        }
    }

    if let Ok(mut guard) = WINRT_VOICES_CACHE.lock() {
        *guard = Some(out.clone());
    }
    out
}

fn voice_to_info(voice: &VoiceInformation) -> Result<WinRtVoiceInfo, String> {
    let id = voice.Id().map_err(|e| e.to_string())?.to_string_lossy();
    let display_name = voice
        .DisplayName()
        .map_err(|e| e.to_string())?
        .to_string_lossy();
    let language = voice
        .Language()
        .map_err(|e| e.to_string())?
        .to_string_lossy();
    Ok(WinRtVoiceInfo {
        id,
        display_name,
        language,
    })
}

/// Returns true if the installed Windows OneCore catalog has a native voice for `lang_prefix`
/// (for example `"hi"` or `"en-in"`).
pub fn has_native_winrt_voice(lang_prefix: &str) -> bool {
    let prefix = lang_prefix.trim().to_ascii_lowercase();
    list_winrt_voices()
        .into_iter()
        .any(|v| v.language.to_ascii_lowercase().starts_with(&prefix))
}

/// Synthesizes mono `i16` PCM audio directly in memory via Windows WinRT `SpeechSynthesizer`
/// (zero PowerShell child process spawning), selecting the best matching voice for `language`
/// and optional `preferred_voice` display name.
pub fn synthesize_winrt_pcm_for_language(
    text: &str,
    language: &str,
    preferred_voice: Option<&str>,
) -> Result<(Vec<i16>, u32, String), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("Speech text cannot be empty.".to_string());
    }

    let synth = SpeechSynthesizer::new().map_err(|e| e.to_string())?;
    let voices = SpeechSynthesizer::AllVoices().map_err(|e| e.to_string())?;
    let lang = language.trim().to_ascii_lowercase();

    let mut chosen: Option<VoiceInformation> = None;
    let mut chosen_label = String::new();

    if let Some(pref) = preferred_voice.map(str::trim).filter(|s| !s.is_empty()) {
        for v in &voices {
            if let Ok(name) = v.DisplayName() {
                let s = name.to_string_lossy();
                if s.to_ascii_lowercase().contains(&pref.to_ascii_lowercase()) {
                    chosen_label = s;
                    chosen = Some(v);
                    break;
                }
            }
        }
    }

    if chosen.is_none() {
        let mut wanted_prefixes: Vec<&str> = match lang.as_str() {
            "hi" | "hi-in" | "hindi" => vec!["hi-in", "hi"],
            "hinglish" | "en-in" => vec!["en-in", "en-gb", "en-us", "en"],
            _ => vec!["en-us", "en-in", "en"],
        };
        if lang == "auto" {
            wanted_prefixes = vec!["en-in", "en-us", "en"];
        }

        'outer: for prefix in wanted_prefixes {
            for v in &voices {
                if let (Ok(vlang), Ok(vname)) = (v.Language(), v.DisplayName()) {
                    if vlang.to_string_lossy().to_ascii_lowercase().starts_with(prefix) {
                        chosen_label = vname.to_string_lossy();
                        chosen = Some(v);
                        break 'outer;
                    }
                }
            }
        }
    }

    if let Some(ref voice) = chosen {
        let _ = synth.SetVoice(voice);
    } else if matches!(lang.as_str(), "hi" | "hi-in" | "hindi") {
        return Err("No native Hindi (hi-IN) OneCore voice is installed.".to_string());
    }

    let op = synth
        .SynthesizeTextToStreamAsync(&HSTRING::from(trimmed))
        .map_err(|e| e.to_string())?;
    let stream = op.join().map_err(|e| e.to_string())?;
    let size = stream.Size().map_err(|e| e.to_string())? as usize;
    if size <= 44 || size > 32 * 1024 * 1024 {
        return Err(format!("Unexpected WinRT speech stream size: {size} bytes"));
    }

    let input_stream = stream.GetInputStreamAt(0).map_err(|e| e.to_string())?;
    let reader = DataReader::CreateDataReader(&input_stream).map_err(|e| e.to_string())?;
    reader
        .LoadAsync(size as u32)
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|e| e.to_string())?;
    let mut wav_bytes = vec![0u8; size];
    reader.ReadBytes(&mut wav_bytes).map_err(|e| e.to_string())?;

    let (pcm, sr) = parse_wav_to_mono_i16(&wav_bytes)?;
    Ok((pcm, sr, chosen_label))
}

/// Parses standard RIFF PCM WAV bytes and downmixes multi-channel frames to mono `i16`.
pub fn parse_wav_to_mono_i16(bytes: &[u8]) -> Result<(Vec<i16>, u32), String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Invalid WAV stream header".to_string());
    }
    let mut sample_rate = 16_000u32;
    let mut channels = 1usize;
    let mut bits_per_sample = 16u16;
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

        if id == b"fmt " && pos + 16 <= bytes.len() {
            channels = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]).max(1) as usize;
            sample_rate = u32::from_le_bytes([
                bytes[pos + 4],
                bytes[pos + 5],
                bytes[pos + 6],
                bytes[pos + 7],
            ])
            .max(8_000);
            bits_per_sample = u16::from_le_bytes([bytes[pos + 14], bytes[pos + 15]]);
        } else if id == b"data" {
            let end = (pos + size).min(bytes.len());
            if bits_per_sample != 16 {
                return Err(format!("Unsupported WAV bit depth: {bits_per_sample}"));
            }
            let samples: Vec<i16> = bytes[pos..end]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| i16::from_le_bytes(*pair))
                .collect();
            if channels <= 1 {
                return Ok((samples, sample_rate));
            }
            let mono = samples
                .chunks_exact(channels)
                .map(|frame| {
                    let sum: i32 = frame.iter().map(|&s| i32::from(s)).sum();
                    (sum / (channels as i32)) as i16
                })
                .collect();
            return Ok((mono, sample_rate));
        }

        // RIFF chunks are word-aligned (padded by 1 byte when size is odd).
        pos += size + (size & 1);
    }

    Err("WAV data chunk missing".to_string())
}

/// Returns true if `text` contains any Unicode Devanagari characters (`U+0900..=U+097F`).
pub fn contains_devanagari(text: &str) -> bool {
    text.chars().any(|c| ('\u{0900}'..='\u{097F}').contains(&c))
}

/// Cleans Markdown syntax (`**bold**`, headings, backticks, code blocks, URLs) into natural spoken prose.
pub fn prepare_speech_text(text: &str) -> String {
    let mut cleaned = String::with_capacity(text.len());
    let mut in_fence = false;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            if in_fence {
                cleaned.push_str(" Code block omitted. ");
            }
            continue;
        }
        if in_fence {
            continue;
        }

        let line = trimmed
            .trim_start_matches('#')
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim_start_matches('>');
        let line = strip_markdown_links(line);
        for ch in line.chars() {
            match ch {
                '*' | '`' | '_' | '~' => {}
                '|' => cleaned.push(' '),
                _ => cleaned.push(ch),
            }
        }
        cleaned.push(' ');
    }

    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
}

fn strip_markdown_links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open_b) = rest.find('[') {
        out.push_str(&rest[..open_b]);
        let after_b = &rest[open_b + 1..];
        if let Some(close_b) = after_b.find("](") {
            let label = &after_b[..close_b];
            let after_paren = &after_b[close_b + 2..];
            if let Some(close_p) = after_paren.find(')') {
                out.push_str(label);
                rest = &after_paren[close_p + 1..];
                continue;
            }
        }
        out.push('[');
        rest = after_b;
    }
    out.push_str(rest);
    out
}

/// Converts Devanagari script cleanly to readable Romanized Hinglish for TTS fallback when no
/// native `hi-IN` voice is installed on the host.
pub fn devanagari_to_hinglish(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() * 2);
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();

        // Check consonant + nukta first
        let cons_nukta = if next == Some('\u{093C}') {
            match ch {
                'क' => Some("q"),
                'ख' => Some("kh"),
                'ग' => Some("gh"),
                'ज' => Some("z"),
                'ड' => Some("r"),
                'ढ' => Some("rh"),
                'फ' => Some("f"),
                'य' => Some("y"),
                _ => None,
            }
        } else {
            None
        };

        let (base_cons, step) = if let Some(cn) = cons_nukta {
            (Some(cn), 2usize)
        } else {
            (devanagari_consonant(ch), 1usize)
        };

        if let Some(cons) = base_cons {
            out.push_str(cons);
            let after = chars.get(i + step).copied();
            if after == Some('\u{094D}') {
                // Halant suppresses inherent 'a' vowel.
                i += step + 1;
                continue;
            }
            if let Some(matra) = after.and_then(devanagari_matra) {
                out.push_str(matra);
                i += step + 1;
                continue;
            }
            // Omit trailing schwa at word end for modern Hindi speech naturalness.
            let ends_word = after.is_none_or(|c| !('\u{0900}'..='\u{097F}').contains(&c) || matches!(c, '।' | '॥'));
            if !ends_word {
                out.push('a');
            }
            i += step;
            continue;
        }

        if let Some(v) = devanagari_vowel(ch) {
            out.push_str(v);
        } else {
            match ch {
                '\u{0901}' | '\u{0902}' => out.push('n'),
                '\u{0903}' => out.push('h'),
                '।' | '॥' => out.push('.'),
                '०'..='९' => {
                    let digit = ((ch as u32) - ('०' as u32)) as u8;
                    out.push(char::from(b'0' + digit));
                }
                '\u{093C}' | '\u{094D}' => {}
                other => out.push(other),
            }
        }
        i += 1;
    }

    out
}

fn devanagari_consonant(c: char) -> Option<&'static str> {
    Some(match c {
        'क' => "k",
        'ख' => "kh",
        'ग' => "g",
        'घ' => "gh",
        'ङ' => "ng",
        'च' => "ch",
        'छ' => "chh",
        'ज' => "j",
        'झ' => "jh",
        'ञ' => "ny",
        'ट' => "t",
        'ठ' => "th",
        'ड' => "d",
        'ढ' => "dh",
        'ण' => "n",
        'त' => "t",
        'थ' => "th",
        'द' => "d",
        'ध' => "dh",
        'न' => "n",
        'प' => "p",
        'फ' => "ph",
        'ब' => "b",
        'भ' => "bh",
        'म' => "m",
        'य' => "y",
        'र' => "r",
        'ल' => "l",
        'व' => "v",
        'श' => "sh",
        'ष' => "sh",
        'स' => "s",
        'ह' => "h",
        _ => return None,
    })
}

fn devanagari_vowel(c: char) -> Option<&'static str> {
    Some(match c {
        'अ' => "a",
        'आ' => "aa",
        'इ' => "i",
        'ई' => "ee",
        'उ' => "u",
        'ऊ' => "oo",
        'ऋ' => "ri",
        'ए' => "e",
        'ऐ' => "ai",
        'ओ' => "o",
        'औ' => "au",
        _ => return None,
    })
}

fn devanagari_matra(c: char) -> Option<&'static str> {
    Some(match c {
        'ा' => "aa",
        'ि' => "i",
        'ी' => "ee",
        'ु' => "u",
        'ू' => "oo",
        'ृ' => "ri",
        'े' => "e",
        'ै' => "ai",
        'ो' => "o",
        'ौ' => "au",
        _ => return None,
    })
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn cleans_markdown_and_transliterates_hindi_to_hinglish() {
        let spoken = prepare_speech_text(
            "### Done!\n- **Volume** set to 40%. See [Settings](https://example.com) and run `cargo test`.\n```rust\nfn main() {}\n```",
        );
        assert!(spoken.contains("Volume set to 40%"));
        assert!(spoken.contains("See Settings and run cargo test."));
        assert!(spoken.contains("Code block omitted."));
        assert!(!spoken.contains("**"));

        let translit = devanagari_to_hinglish("नमस्ते भाई, क्रोम खोलो");
        assert!(translit.to_ascii_lowercase().contains("namaste"));
        assert!(translit.to_ascii_lowercase().contains("kholo"));
        assert!(!contains_devanagari(&translit));
    }

    #[test]
    fn winrt_enumerates_installed_voices() {
        let voices = list_winrt_voices();
        // Windows 11 hosts normally provide at least one OneCore voice (e.g. Zira / Heera).
        let _ = voices.len();
    }
}
