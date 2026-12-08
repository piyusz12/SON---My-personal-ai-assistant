//! Chunk-resilient Server-Sent Events (SSE) parser (`SON V5.1`).
//!
//! Handles arbitrary TCP frame splits, UTF-8 multi-byte character boundaries, `\r\n` / `\n` / `\r`
//! line endings, multi-line `data:` concatenation, `: comment` keep-alives, `event:` / `id:` /
//! `retry:` fields, and clean EOF flushing.

use crate::provider::ProviderError;

/// A single parsed SSE event frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
    pub id: Option<String>,
    pub retry_ms: Option<u64>,
}

/// Stateful incremental SSE parser safe across arbitrary byte chunk boundaries.
#[derive(Debug, Default)]
pub struct SseParser {
    utf8_pending: Vec<u8>,
    line_buf: String,
    last_was_cr: bool,
    current_event: Option<String>,
    current_data: Vec<String>,
    current_id: Option<String>,
    current_retry: Option<u64>,
    has_fields: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw bytes received from an HTTP body stream and returns all completed SSE events.
    pub fn feed_bytes(&mut self, bytes: &[u8]) -> Result<Vec<SseEvent>, ProviderError> {
        if bytes.is_empty() {
            return Ok(Vec::new());
        }
        self.utf8_pending.extend_from_slice(bytes);
        let decoded = self.drain_valid_utf8();
        Ok(self.feed_str(&decoded))
    }

    /// Flushes any trailing incomplete UTF-8 sequence or unterminated SSE event at stream EOF.
    pub fn finish(&mut self) -> Result<Vec<SseEvent>, ProviderError> {
        let mut events = Vec::new();
        if !self.utf8_pending.is_empty() {
            let lossy = String::from_utf8_lossy(&self.utf8_pending).into_owned();
            self.utf8_pending.clear();
            events.extend(self.feed_str(&lossy));
        }
        if !self.line_buf.is_empty() {
            let remaining = std::mem::take(&mut self.line_buf);
            if let Some(ev) = self.process_line(&remaining) {
                events.push(ev);
            }
        }
        if let Some(ev) = self.flush_event() {
            events.push(ev);
        }
        Ok(events)
    }

    fn drain_valid_utf8(&mut self) -> String {
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.utf8_pending) {
                Ok(valid) => {
                    out.push_str(valid);
                    self.utf8_pending.clear();
                    break;
                }
                Err(err) => {
                    let valid_up_to = err.valid_up_to();
                    if valid_up_to > 0 {
                        if let Ok(valid) = std::str::from_utf8(&self.utf8_pending[..valid_up_to]) {
                            out.push_str(valid);
                        }
                        self.utf8_pending.drain(..valid_up_to);
                    }
                    match err.error_len() {
                        None => {
                            // Incomplete UTF-8 codepoint split across chunks; wait for next chunk.
                            break;
                        }
                        Some(bad_len) => {
                            // Invalid UTF-8 bytes inside stream: emit replacement char and advance past invalid bytes.
                            out.push('\u{FFFD}');
                            let drain_n = bad_len.min(self.utf8_pending.len());
                            self.utf8_pending.drain(..drain_n);
                        }
                    }
                }
            }
        }
        out
    }

    fn feed_str(&mut self, text: &str) -> Vec<SseEvent> {
        let mut out = Vec::new();
        for ch in text.chars() {
            match ch {
                '\r' => {
                    self.last_was_cr = true;
                    let line = std::mem::take(&mut self.line_buf);
                    if let Some(ev) = self.process_line(&line) {
                        out.push(ev);
                    }
                }
                '\n' => {
                    if self.last_was_cr {
                        self.last_was_cr = false;
                        continue;
                    }
                    let line = std::mem::take(&mut self.line_buf);
                    if let Some(ev) = self.process_line(&line) {
                        out.push(ev);
                    }
                }
                other => {
                    self.last_was_cr = false;
                    self.line_buf.push(other);
                }
            }
        }
        out
    }

    fn process_line(&mut self, line: &str) -> Option<SseEvent> {
        if line.is_empty() {
            return self.flush_event();
        }
        // SSE comment / keep-alive line
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => {
                self.current_event = Some(value.to_string());
                self.has_fields = true;
            }
            "data" => {
                self.current_data.push(value.to_string());
                self.has_fields = true;
            }
            "id" => {
                if !value.contains('\0') {
                    self.current_id = Some(value.to_string());
                    self.has_fields = true;
                }
            }
            "retry" => {
                if let Ok(ms) = value.trim().parse::<u64>() {
                    self.current_retry = Some(ms);
                    self.has_fields = true;
                }
            }
            _ => {}
        }
        None
    }

    fn flush_event(&mut self) -> Option<SseEvent> {
        if !self.has_fields && self.current_data.is_empty() {
            self.current_event = None;
            self.current_retry = None;
            return None;
        }
        self.has_fields = false;
        let data = std::mem::take(&mut self.current_data).join("\n");
        let event = self.current_event.take();
        let retry_ms = self.current_retry.take();
        let id = self.current_id.clone();
        if data.is_empty() && event.is_none() {
            return None;
        }
        Some(SseEvent {
            event,
            data,
            id,
            retry_ms,
        })
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_crlf_comments_multiline_data_and_split_utf8() {
        let mut parser = SseParser::new();
        let payload = b": keep-alive\r\nevent: delta\r\ndata: {\"t\":\"\xF0\x9F\x9A\x80\"}\r\ndata: line2\r\n\r\n";
        let mut all = Vec::new();
        // Feed 1 byte at a time so every multi-byte UTF-8 sequence, \r\n, and field boundary splits!
        for b in payload {
            all.extend(parser.feed_bytes(&[*b]).unwrap());
        }
        all.extend(parser.finish().unwrap());
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].event.as_deref(), Some("delta"));
        assert_eq!(all[0].data, "{\"t\":\"🚀\"}\nline2");
    }

    #[test]
    fn flushes_trailing_event_without_final_blank_line() {
        let mut parser = SseParser::new();
        let evs = parser.feed_bytes(b"data: [DONE]").unwrap();
        assert!(evs.is_empty());
        let tail = parser.finish().unwrap();
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].data, "[DONE]");
    }
}
