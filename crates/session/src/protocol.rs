//! Streaming private OSC transport. Unknown terminal controls remain byte-for-byte intact.
use serde_json::Value;

#[derive(Debug)]
pub enum Part {
    Data(Vec<u8>),
    Message(Value),
    CursorQuery(bool),
}

pub struct Decoder {
    has_token: bool,
    private_prefix: Vec<u8>,
    pending: Vec<u8>,
    state: u8,
}

// ConPTY can insert a cursor-home repaint inside a long prompt snapshot.
// A literal ESC cannot occur in JSON. Only separate the observed control
// after matching the complete private prefix. Any other damage, including
// another ESC or a different event, must still fail closed.
const CURSOR_HOME: &[u8] = b"\x1b[1;1H";

fn recover_prompt_end(payload: &mut [u8]) -> Option<Value> {
    let pos = payload.iter().position(|&b| b == 0x1b)?;
    if !payload[pos..].starts_with(CURSOR_HOME) {
        return None;
    }
    payload.copy_within(pos + CURSOR_HOME.len().., pos);
    let message: Value =
        serde_json::from_slice(&payload[..payload.len() - CURSOR_HOME.len()]).ok()?;
    (message["event"] == "prompt_end").then_some(message)
}

impl Decoder {
    pub fn new(token: String) -> Self {
        Self {
            private_prefix: format!("\x1b]7776;{token};").into_bytes(),
            has_token: !token.is_empty(),
            pending: Vec::new(),
            state: 0,
        }
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut plain = Vec::new();
        for &b in data {
            match self.state {
                0 if b == 0x1b => {
                    self.pending.push(b);
                    self.state = 1;
                }
                0 => plain.push(b),
                1 if b == b']' => {
                    self.pending.push(b);
                    self.state = 2;
                }
                1 if b == b'[' => {
                    self.pending.push(b);
                    self.state = 3;
                }
                1 => {
                    plain.append(&mut self.pending);
                    if b == 0x1b {
                        self.pending.push(b);
                    } else {
                        plain.push(b);
                        self.state = 0;
                    }
                }
                3 => {
                    self.pending.push(b);
                    if (0x40..=0x7e).contains(&b) || self.pending.len() > 4096 {
                        if self.pending == b"\x1b[6n" || self.pending == b"\x1b[?6n" {
                            if !plain.is_empty() {
                                parts.push(Part::Data(std::mem::take(&mut plain)));
                            }
                            parts.push(Part::CursorQuery(self.pending == b"\x1b[?6n"));
                            self.pending.clear();
                        } else {
                            plain.append(&mut self.pending);
                        }
                        self.state = 0;
                    }
                }
                _ => {
                    self.pending.push(b);
                    let bel = b == 7;
                    let st = self.pending.ends_with(b"\x1b\\");
                    if bel || st {
                        let end = self.pending.len() - if bel { 1 } else { 2 };
                        if self.pending[..end].starts_with(&self.private_prefix) {
                            let json = &mut self.pending[self.private_prefix.len()..end];
                            if !plain.is_empty() {
                                parts.push(Part::Data(std::mem::take(&mut plain)));
                            }
                            if let Ok(message) = serde_json::from_slice(json) {
                                parts.push(Part::Message(message));
                            } else if self.has_token
                                && let Some(message) = recover_prompt_end(json)
                            {
                                parts.push(Part::Data(CURSOR_HOME.to_vec()));
                                parts.push(Part::Message(message));
                            }
                        } else {
                            plain.append(&mut self.pending);
                        }
                        self.pending.clear();
                        self.state = 0;
                    } else if self.pending.len() > 1_048_576
                        && (!self.pending.starts_with(&self.private_prefix)
                            || self.pending.len() > 32 * 1_048_576)
                    {
                        // A 1 MiB UTF-8 paste can expand several times under
                        // PowerShell's ASCII JSON encoder, and buffer.context
                        // may repeat the current token. Pipe frames exceeding
                        // 1 MiB fall back to this authenticated OSC path.
                        // Unknown OSC retains the smaller defensive bound.
                        plain.append(&mut self.pending);
                        self.state = 0;
                    }
                }
            }
        }
        if !plain.is_empty() {
            parts.push(Part::Data(plain));
        }
        parts
    }

    pub fn finish(&mut self) -> Vec<u8> {
        self.state = 0;
        std::mem::take(&mut self.pending)
    }
}

pub fn utf16_to_byte(value: &str, offset: usize) -> Option<usize> {
    let mut units = 0;
    for (byte, ch) in value.char_indices() {
        if units == offset {
            return Some(byte);
        }
        units += ch.len_utf16();
        if units > offset {
            return None;
        }
    }
    (units == offset).then_some(value.len())
}

pub fn byte_to_utf16(value: &str, offset: usize) -> Option<usize> {
    value.get(..offset).map(|s| s.encode_utf16().count())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn osc_survives_every_chunk_boundary_and_semicolon_in_json() {
        let input = b"before\x1b]7776;secret;{\"event\":\"buffer\",\"line\":\"a;b\"}\x07after";
        for split in 0..=input.len() {
            let mut decoder = Decoder::new("secret".into());
            let mut parts = decoder.feed(&input[..split]);
            parts.extend(decoder.feed(&input[split..]));
            let mut output = Vec::new();
            let mut messages = Vec::new();
            for part in parts {
                match part {
                    Part::Data(d) => output.extend(d),
                    Part::Message(v) => messages.push(v),
                    Part::CursorQuery(_) => panic!(),
                }
            }
            assert_eq!(output, b"beforeafter");
            assert_eq!(messages[0]["line"], "a;b");
        }
    }
    #[test]
    fn ascii_escaped_unicode_paste_survives_the_pipe_fallback_frame_size() {
        let mut frame = b"\x1b]7776;secret;{\"event\":\"buffer\",\"line\":\"".to_vec();
        for _ in 0..200_000 {
            frame.extend_from_slice(b"\\u4f60");
        }
        frame.extend_from_slice(b"\",\"cursor\":200000}\x07");
        let mut decoder = Decoder::new("secret".into());
        let mut messages = Vec::new();
        for chunk in frame.chunks(16_384) {
            for part in decoder.feed(chunk) {
                match part {
                    Part::Message(value) => messages.push(value),
                    _ => panic!("private Unicode frame escaped into terminal output"),
                }
            }
        }
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["line"].as_str().unwrap(), "你".repeat(200_000));
    }
    #[test]
    fn conpty_home_survives_a_split_private_prompt_end() {
        // A prompt containing a long PATH crossed a console write boundary.
        // Reproduce the capture with synthetic data, including a JSON escape.
        let mut frame = b"before\x1b]7776;secret;{\"event\":\"prompt_end\",\"path\":\"".to_vec();
        let path = "p;".repeat(4500);
        frame.extend_from_slice(path.as_bytes());
        frame.extend_from_slice(b"\\\x1b[1;1H\\bin\"}");
        for terminator in [b"\x07".as_slice(), b"\x1b\\"] {
            let input = [frame.as_slice(), terminator, b"after"].concat();
            for size in [1, 5, 4096, 8192, input.len()] {
                let mut decoder = Decoder::new("secret".into());
                let mut data = Vec::new();
                let mut events = Vec::new();
                for chunk in input.chunks(size) {
                    for part in decoder.feed(chunk) {
                        match part {
                            Part::Data(d) => data.extend(d),
                            Part::Message(value) => {
                                assert_eq!(data, b"before\x1b[1;1H");
                                events.push(value);
                            }
                            Part::CursorQuery(_) => panic!("unexpected cursor query"),
                        }
                    }
                }
                assert!(decoder.finish().is_empty());
                assert_eq!(data, b"before\x1b[1;1Hafter");
                assert_eq!(events.len(), 1);
                assert_eq!(events[0]["event"], "prompt_end");
                assert_eq!(events[0]["path"], format!("{path}\\bin"));
            }
        }
    }

    #[test]
    fn damaged_osc_does_not_authorize_controls_or_edits() {
        for body in [
            "{\"event\":\"buffer\",\"line\":\"a\x1b[1;1Hb\"}",
            "{\"event\":\"prompt_end\",\"path\":\"a\x1b[6nb\"}",
            "{\"event\":\"prompt_end\",\"path\":\"a\x1b[2Jb\"}",
            "{\"event\":\"prompt_end\",\"path\":\"a\x1b[1;1Hb\x1b[1;1H\"}",
            "{\"event\":\"prompt_end\",\"path\":\"a\x1b[1;1Hb\"",
        ] {
            let mut decoder = Decoder::new("secret".into());
            let input = format!("\x1b]7776;secret;{body}\x07");
            assert!(decoder.feed(input.as_bytes()).is_empty());
            let good = b"\x1b]7776;secret;{\"event\":\"buffer\",\"line\":\"ok\"}\x07";
            assert!(
                matches!(decoder.feed(good).as_slice(), [Part::Message(v)] if v["line"] == "ok")
            );
        }
        let mut decoder = Decoder::new("secret".into());
        let other = b"\x1b]7776;wrong;{\"event\":\"prompt_end\",\"path\":\"a\x1b[1;1Hb\"}\x07";
        assert!(matches!(decoder.feed(other).as_slice(), [Part::Data(data)] if data == other));
    }
    #[test]
    fn unrelated_osc_is_unchanged() {
        let raw = b"\x1b]52;c;aGVsbG8=\x1b\\\x1b]7776;wrong;{}\x07";
        let mut decoder = Decoder::new("secret".into());
        let out: Vec<u8> = decoder
            .feed(raw)
            .into_iter()
            .flat_map(|p| match p {
                Part::Data(d) => d,
                _ => panic!(),
            })
            .collect();
        assert_eq!(out, raw);
    }
    #[test]
    fn offset_units_are_not_interchangeable() {
        assert_eq!(utf16_to_byte("a你😀b", 4), Some(8));
        assert_eq!(utf16_to_byte("a你😀b", 3), None);
        assert_eq!(byte_to_utf16("a你😀b", 8), Some(4));
        assert_eq!(byte_to_utf16("a你😀b", 2), None);
    }
    #[test]
    fn cursor_queries_are_handled_at_every_split_without_swallowing_styling() {
        let bytes = b"\x1b[32mtext\x1b[6n\x1b[?6n\x1b[0m";
        for split in 0..=bytes.len() {
            let mut decoder = Decoder::new("token".into());
            let mut parts = decoder.feed(&bytes[..split]);
            parts.extend(decoder.feed(&bytes[split..]));
            let mut output = Vec::new();
            let mut queries = Vec::new();
            for part in parts {
                match part {
                    Part::Data(d) => output.extend(d),
                    Part::CursorQuery(p) => queries.push(p),
                    _ => panic!(),
                }
            }
            assert_eq!(output, b"\x1b[32mtext\x1b[0m");
            assert_eq!(queries, [false, true]);
        }
    }
}
