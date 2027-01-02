//! Reproducible real-PTY adapter validation. No user profile or terminal settings are edited.
use crate::{
    engine::CommandIndex,
    protocol::{Decoder, Part},
    pty,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
#[cfg(windows)]
use std::sync::{Arc, Mutex};

struct Observation {
    bytes: Vec<u8>,
    arrived: Instant,
    qpc: Option<i64>,
    native_viewport: Option<String>,
}
type ObservedChunk = std::result::Result<Observation, String>;

/// The pinned ConPTY asks for both the inherited cursor and DA1 before
/// starting its client. Without the latter it waits about a second. Match
/// only the initial window, CPR, DA1, focus and Win32 input mode sequence.
/// Never search application output for queries or filter any display bytes.
#[cfg(any(windows, test))]
#[derive(Default)]
struct ConptyOpening(usize);

#[cfg(any(windows, test))]
impl ConptyOpening {
    const OPEN: &[u8] = b"\x1b[1t\x1b[6n\x1b[c\x1b[?1004h\x1b[?9001h";

    fn matched(&self) -> bool {
        self.0 == Self::OPEN.len()
    }

    fn reply(&mut self, bytes: &[u8]) -> Option<&'static [u8]> {
        if self.0 >= Self::OPEN.len() {
            return None;
        }
        let rest = &Self::OPEN[self.0..];
        let n = rest.len().min(bytes.len());
        if rest[..n] != bytes[..n] {
            self.0 = usize::MAX;
            return None;
        }
        self.0 += n;
        // VT100, no optional features.
        self.matched().then_some(b"\x1b[?1;0c")
    }
}

/// Keep the explicit benchmark environment consistent with its actual child.
/// A requested native path without a frozen model is rejected before spawn.
pub fn inherit_native_observer_environment(environment: &mut BTreeMap<String, String>) {
    for key in [
        "BLUEBERRY_NATIVE_MODEL_DLL",
        "BLUEBERRY_NATIVE_MODEL_SHA256",
        "BLUEBERRY_NATIVE_OVERLAY",
    ] {
        if let Ok(value) = std::env::var(key) {
            environment.insert(key.into(), value);
        }
    }
    if environment
        .get("BLUEBERRY_NATIVE_MODEL_DLL")
        .is_some_and(|value| !value.is_empty())
    {
        environment.insert("TERM_PROGRAM".into(), "blueberry-native-model".into());
    }
}
use std::{
    borrow::Cow,
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

// The shell's prompt snapshot can contain the entire process environment.
// Only the event and numeric process ID belong on the diagnostic channel.
// Keep the original message intact for the host's session index.
pub(crate) fn diagnostic_event(value: &Value) -> Cow<'_, Value> {
    if value["event"] == "prompt_end" {
        Cow::Owned(json!({"event":"prompt_end","pid":value["pid"].as_u64()}))
    } else {
        Cow::Borrowed(value)
    }
}

fn event_evidence(events: &VecDeque<Value>) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec_pretty(&events.iter().map(diagnostic_event).collect::<Vec<_>>())
}

pub struct Harness {
    session: pty::Session,
    receive: mpsc::Receiver<ObservedChunk>,
    native_viewport: Option<String>,
    #[cfg(windows)]
    native: Option<Arc<Mutex<crate::native_observer::NativeObserver>>>,
    #[cfg(windows)]
    started_at: Instant,
    #[cfg(windows)]
    opening: ConptyOpening,
    #[cfg(windows)]
    pub(crate) spawn_qpc: Option<i64>,
    #[cfg(windows)]
    pub(crate) spawn_points: pty::SpawnPoints,
    last_output_arrival: Option<Instant>,
    last_output_qpc: Option<i64>,
    diagnostic: bool,
    decoder: Decoder,
    messages: VecDeque<Value>,
    interaction_events: VecDeque<Value>,
    screen: vt100::Parser,
    trace: Vec<u8>,
    protocol_seen: bool,
    known_empty_buffer: bool,
    last_capabilities: Option<Value>,
    cursor_replies: VecDeque<Value>,
    completed_frames: Option<CompletedFrames>,
}

/// Opt-in functional-test observer. Normal timing probes do not scan or clone
/// frames. The marker already terminates ordinary Direct renderer output.
#[derive(Default)]
struct CompletedFrames {
    prefix: usize,
    sequence: u64,
    screen: Option<vt100::Screen>,
}

impl CompletedFrames {
    fn process(&mut self, parser: &mut vt100::Parser, data: &[u8]) {
        const END: &[u8] = b"\x1b]1337;BlueberryFrame\x07";
        let mut start = 0;
        for (index, byte) in data.iter().enumerate() {
            if *byte == END[self.prefix] {
                self.prefix += 1;
            } else {
                self.prefix = usize::from(*byte == END[0]);
            }
            if self.prefix == END.len() {
                parser.process(&data[start..=index]);
                start = index + 1;
                self.screen = Some(parser.screen().clone());
                self.sequence += 1;
                self.prefix = 0;
            }
        }
        parser.process(&data[start..]);
    }
}

impl Harness {
    #[cfg(windows)]
    pub(crate) fn answered_opening(&self) -> bool {
        self.opening.matched()
    }

    pub fn observe_completed_frames(&mut self) {
        self.completed_frames = Some(CompletedFrames::default());
    }

    /// Cursor and soft-wrap metadata from the same complete frame as the menu.
    pub fn completed_screen(&self) -> Option<(u64, &vt100::Screen)> {
        let frames = self.completed_frames.as_ref()?;
        Some((frames.sequence, frames.screen.as_ref()?))
    }

    pub fn completed_frame(&self) -> Option<(u64, String)> {
        let (sequence, screen) = self.completed_screen()?;
        Some((
            sequence,
            screen
                .rows(0, screen.size().1)
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }

    /// Preserve synthetic fixture state on success or failure, outside timing.
    pub fn save_evidence(&self, directory: &Path) -> Result<()> {
        std::fs::write(directory.join("probe-screen.txt"), self.viewport_contents())?;
        if let Some((sequence, screen)) = self.completed_frame() {
            std::fs::write(
                directory.join("probe-completed-frame.json"),
                serde_json::to_vec_pretty(&json!({"sequence":sequence,"screen":screen}))?,
            )?;
        }
        std::fs::write(directory.join("probe-output-tail.bin"), &self.trace)?;
        std::fs::write(
            directory.join("probe-pending-events.json"),
            event_evidence(&self.messages)?,
        )?;
        std::fs::write(
            directory.join("probe-interaction-events.json"),
            event_evidence(&self.interaction_events)?,
        )?;
        std::fs::write(
            directory.join("probe-capabilities.json"),
            serde_json::to_vec_pretty(&self.last_capabilities)?,
        )?;
        std::fs::write(
            directory.join("probe-cursor-replies.json"),
            serde_json::to_vec_pretty(&self.cursor_replies)?,
        )?;
        Ok(())
    }
    pub fn last_output_qpc(&self) -> Option<i64> {
        self.last_output_qpc
    }
    pub fn diagnostic(&self) -> bool {
        self.diagnostic
    }
    pub fn start(
        program: &Path,
        args: &[String],
        cwd: &Path,
        env: &BTreeMap<String, String>,
        token: String,
    ) -> Result<Self> {
        #[cfg(windows)]
        let native = crate::native_observer::NativeObserver::configured(env)?;
        let diagnostic = args.iter().any(|arg| arg == "--trace")
            || env.get("BLUEBERRY_PROBE_QPC").is_some_and(|v| v == "1");
        #[cfg(windows)]
        let spawn_qpc = diagnostic.then(crate::latency_layers::qpc).transpose()?;
        #[cfg(windows)]
        let started_at = Instant::now();
        let mut spawn_points = pty::SpawnPoints::default();
        let mut session = pty::spawn_observed(
            program,
            args,
            cwd,
            env,
            30,
            120,
            (cfg!(windows) && diagnostic).then_some(&mut spawn_points),
        )?;
        let mut reader = std::mem::replace(&mut session.reader, Box::new(std::io::empty()));
        let (send, receive) = mpsc::channel();
        #[cfg(windows)]
        let native_reader = native.clone();
        thread::spawn(move || {
            let mut buffer = [0u8; 16384];
            while let Ok(n) = reader.read(&mut buffer) {
                let arrived = Instant::now();
                if n == 0 {
                    break;
                }
                #[cfg(windows)]
                let native_viewport = if let Some(native) = &native_reader {
                    let result = native
                        .lock()
                        .map_err(|_| anyhow::anyhow!("native observer poisoned"))
                        .and_then(|mut native| {
                            native.write(&buffer[..n])?;
                            native.snapshot()
                        });
                    match result {
                        Ok(viewport) => Some(viewport),
                        Err(error) => {
                            let _ = send.send(Err(format!("native observer: {error:#}")));
                            break;
                        }
                    }
                } else {
                    None
                };
                #[cfg(windows)]
                let arrived = if native_viewport.is_some() {
                    Instant::now()
                } else {
                    arrived
                };
                #[cfg(not(windows))]
                let native_viewport = None;
                #[cfg(windows)]
                let qpc = if diagnostic {
                    crate::latency_layers::qpc().ok()
                } else {
                    None
                };
                #[cfg(not(windows))]
                let qpc = None;
                if send
                    .send(Ok(Observation {
                        bytes: buffer[..n].to_vec(),
                        arrived,
                        qpc,
                        native_viewport,
                    }))
                    .is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            session,
            receive,
            native_viewport: None,
            decoder: Decoder::new(token),
            messages: VecDeque::new(),
            interaction_events: VecDeque::new(),
            screen: vt100::Parser::new(30, 120, 1024),
            trace: Vec::new(),
            protocol_seen: false,
            known_empty_buffer: false,
            last_capabilities: None,
            cursor_replies: VecDeque::new(),
            completed_frames: None,
            last_output_arrival: None,
            last_output_qpc: None,
            diagnostic,
            #[cfg(windows)]
            native,
            #[cfg(windows)]
            opening: ConptyOpening::default(),
            #[cfg(windows)]
            started_at,
            #[cfg(windows)]
            spawn_qpc,
            #[cfg(windows)]
            spawn_points,
        })
    }
    pub fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.known_empty_buffer = false;
        self.session.writer.write_all(bytes)?;
        self.session.writer.flush()?;
        Ok(())
    }
    /// Type real text using native key identity on Windows. `send` remains the
    /// raw wire API for control sequences, paste transactions and fault tests.
    pub fn send_text(&mut self, text: &str) -> Result<()> {
        #[cfg(windows)]
        {
            self.send(&crate::input::windows_text_records(text))
        }
        #[cfg(not(windows))]
        {
            self.send(text.as_bytes())
        }
    }
    pub fn pump(&mut self, timeout: Duration) -> Result<()> {
        let Observation {
            bytes,
            arrived,
            qpc,
            native_viewport,
        } = self
            .receive
            .recv_timeout(timeout)
            .with_context(|| {
                format!(
                    "PTY timeout/closed. Screen: {}; raw tail: {:?}",
                    self.screen.screen().contents(),
                    String::from_utf8_lossy(&self.trace)
                )
            })?
            .map_err(anyhow::Error::msg)?;
        self.native_viewport = native_viewport;
        for part in self.decoder.feed(&bytes) {
            match part {
                Part::Data(data) => {
                    self.last_output_arrival = Some(arrived);
                    self.last_output_qpc = qpc;
                    self.trace.extend_from_slice(&data);
                    if self.trace.len() > 4096 {
                        self.trace.drain(..self.trace.len() - 4096);
                    }
                    if let Some(frames) = &mut self.completed_frames {
                        frames.process(&mut self.screen, &data);
                    } else {
                        self.screen.process(&data);
                    }
                }
                Part::Message(value) => {
                    self.protocol_seen = true;
                    // Preserve consumed editor events for failed functional
                    // probes. Timing runs neither clone nor retain them.
                    if self.diagnostic
                        && matches!(
                            value["event"].as_str(),
                            Some(
                                "buffer"
                                    | "navigation_presented"
                                    | "prompt_end"
                                    | "editing"
                                    | "execute"
                            )
                        )
                    {
                        if self.interaction_events.len() == 256 {
                            self.interaction_events.pop_front();
                        }
                        self.interaction_events.push_back(value.clone());
                    }
                    if value["event"] == "capabilities" {
                        self.last_capabilities = Some(value.clone());
                    }
                    match value["event"].as_str() {
                        Some("prompt_end") => self.known_empty_buffer = true,
                        Some("buffer") => self.known_empty_buffer = value["line"] == "",
                        Some("execute" | "editing") => self.known_empty_buffer = false,
                        _ => {}
                    }
                    self.messages.push_back(value);
                }
                Part::CursorQuery(private) => {
                    #[cfg(windows)]
                    if self.native.is_some() {
                        // The real parser already queued its response. Never
                        // inject a second cursor response into the editor.
                        continue;
                    }
                    let (row, col) = self.screen.screen().cursor_position();
                    if self.diagnostic {
                        #[cfg(windows)]
                        let reply_qpc = crate::latency_layers::qpc().ok();
                        #[cfg(not(windows))]
                        let reply_qpc: Option<i64> = None;
                        if self.cursor_replies.len() == 256 {
                            self.cursor_replies.pop_front();
                        }
                        self.cursor_replies.push_back(json!({
                            "query_qpc": qpc,
                            "reply_qpc": reply_qpc,
                            "queue_delay_ms": arrived.elapsed().as_secs_f64() * 1000.0,
                            "row": row + 1,
                            "column": col + 1,
                            "private": private,
                        }));
                    }
                    // A terminal cursor response is not an editor keystroke.
                    // Preserve the last confirmed empty-buffer state, especially
                    // when ConPTY asks for its position after prompt_end.
                    self.session.writer.write_all(
                        format!(
                            "\x1b[{}{};{}R",
                            if private { "?" } else { "" },
                            row + 1,
                            col + 1
                        )
                        .as_bytes(),
                    )?;
                    self.session.writer.flush()?;
                }
            }
        }
        #[cfg(windows)]
        if let Some(native) = &self.native {
            let replies = native
                .lock()
                .map_err(|_| anyhow::anyhow!("native observer poisoned"))?
                .replies()?;
            for reply in replies {
                self.session.writer.write_all(&reply)?;
            }
            self.session.writer.flush()?;
        } else if let Some(reply) = self.opening.reply(&bytes) {
            // The decoder above must answer CPR first. Native parsers own
            // their entire reply stream, including device attributes.
            self.session.writer.write_all(reply)?;
            self.session.writer.flush()?;
        }
        Ok(())
    }
    pub fn event(&mut self, name: &str, timeout: Duration) -> Result<Value> {
        self.event_any(&[name], timeout)
    }
    /// Observe independently delivered startup events without imposing an order
    /// that discards a command snapshot while waiting for the first prompt.
    pub fn event_any(&mut self, names: &[&str], timeout: Duration) -> Result<Value> {
        let until = Instant::now() + timeout;
        loop {
            while let Some(value) = self.messages.pop_front() {
                let name = value["event"].as_str().unwrap_or_default();
                if name == "error" && !names.contains(&"error") {
                    bail!("Adapter: {value}");
                }
                if names.contains(&name) {
                    return Ok(value);
                }
            }
            self.pump(until.saturating_duration_since(Instant::now()))
                .with_context(|| format!("waiting for adapter events {names:?}"))?;
        }
    }
    pub fn wait_text(&mut self, text: &str, timeout: Duration) -> Result<()> {
        let until = Instant::now() + timeout;
        while !self.screen.screen().contents().contains(text) {
            self.pump(until.saturating_duration_since(Instant::now()))?;
        }
        Ok(())
    }
    pub fn contents(&self) -> String {
        self.screen.screen().contents()
    }
    pub fn screen_snapshot(&self) -> vt100::Screen {
        self.screen.screen().clone()
    }
    /// Arrival of the bytes that most recently changed the VT observation.
    /// This excludes test-thread scheduling and is not a physical pixel time.
    pub fn last_output_arrival(&self) -> Option<Instant> {
        self.last_output_arrival
    }
    /// Physical rows for visual assertions. `contents()` joins soft-wrapped
    /// lines, including historical rows later covered by a menu after resize.
    pub fn viewport_contents(&self) -> String {
        self.screen
            .screen()
            .rows(0, self.screen.screen().size().1)
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end()
            .to_owned()
    }
    /// Strict performance observation; a native parser failure is collection
    /// failure, never a valid slow sample or a missing completion capability.
    pub fn observed_viewport(&self) -> Result<String> {
        #[cfg(windows)]
        if let Some(native) = &self.native {
            native
                .lock()
                .map_err(|_| anyhow::anyhow!("native observer poisoned"))?
                .check_error()?;
            if self.native_viewport.is_none() {
                return Ok(String::new());
            }
        }
        Ok(self
            .native_viewport
            .clone()
            .unwrap_or_else(|| self.viewport_contents()))
    }
    pub fn native_observer_identity(&self) -> Option<Value> {
        #[cfg(windows)]
        if let Some(native) = &self.native {
            return native.lock().ok().map(|native| native.identity());
        }
        None
    }
    #[cfg(windows)]
    pub fn native_history(&self) -> Result<String> {
        self.native
            .as_ref()
            .context("history validation requires the frozen native observer")?
            .lock()
            .map_err(|_| anyhow::anyhow!("native observer poisoned"))?
            .history()
    }
    #[cfg(windows)]
    pub fn native_cell_colors(&self, row: u32, column: u32) -> Result<[u32; 4]> {
        self.native
            .as_ref()
            .context("history validation requires the frozen native observer")?
            .lock()
            .map_err(|_| anyhow::anyhow!("native observer poisoned"))?
            .cell_colors(row, column)
    }
    pub fn observation_start(&self, external: Instant) -> Instant {
        #[cfg(windows)]
        if self.native.is_some() {
            return self.started_at;
        }
        external
    }
    pub fn process_id(&self) -> Option<u32> {
        self.session.child.process_id()
    }
    /// Read-only failure evidence; never interprets a missing trace as a hang.
    pub fn process_status(&mut self) -> Value {
        let pid = self.process_id();
        match self.session.child.try_wait() {
            Ok(Some(status)) => {
                serde_json::json!({"pid":pid,"state":"exited","exit_code":status.exit_code()})
            }
            Ok(None) => serde_json::json!({"pid":pid,"state":"running"}),
            Err(error) => {
                serde_json::json!({"pid":pid,"state":"unknown","error":error.to_string()})
            }
        }
    }
    pub fn capabilities(&self) -> Option<&Value> {
        self.last_capabilities.as_ref()
    }
    pub fn resize(&mut self, rows: u16, cols: u16) -> Result<()> {
        #[cfg(windows)]
        if let Some(native) = &self.native {
            native
                .lock()
                .map_err(|_| anyhow::anyhow!("native observer poisoned"))?
                .resize(rows, cols)?;
        }
        self.session.master.resize(portable_pty::PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        self.screen.screen_mut().set_size(rows, cols);
        Ok(())
    }
    pub fn wait_line(&mut self, text: &str, timeout: Duration) -> Result<()> {
        let until = Instant::now() + timeout;
        while !self.contents().lines().any(|line| line.trim() == text) {
            self.pump(until.saturating_duration_since(Instant::now()))?;
        }
        Ok(())
    }
    pub fn stop(&mut self) -> Result<()> {
        self.session.child.kill()?;
        self.session.child.wait()?;
        Ok(())
    }
    pub fn finish(&mut self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        let needs_cancel = !self.known_empty_buffer;
        self.messages.clear();
        self.trace.clear();
        if needs_cancel {
            if self.protocol_seen {
                // A cancelled empty line need not emit another prompt. Clear
                // the edit and confirm the real buffer before typing exit.
                self.send(b"\x01\x7f")?;
                self.send(b"\x1b[32;5u")?;
                loop {
                    let buffer =
                        self.event("buffer", deadline.saturating_duration_since(Instant::now()))?;
                    if buffer["line"] == "" {
                        break;
                    }
                }
            } else {
                self.send(b"\x01\x7f")?;
                // Release probes use the Windows PSReadLine editing mode.
                // SelectAll + Backspace clears our synthetic input without
                // relying on ETX, which an outer ConPTY can consume as a
                // console control event. This is outside every timed sample.
                let settle = Instant::now() + Duration::from_millis(250).min(timeout);
                while Instant::now() < settle {
                    let _ = self.pump(Duration::from_millis(25));
                }
            }
        }
        self.send(b"exit\r")?;
        self.wait_exit(deadline.saturating_duration_since(Instant::now()))
    }
    /// Wait for a standalone UI to exit without injecting a shell command.
    pub fn wait_exit(&mut self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.session.child.try_wait()? {
                ensure!(
                    status.success(),
                    "Host exited with code {}",
                    status.exit_code()
                );
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "Host did not exit normally before timeout; screen:\n{}\nrecent cursor replies (newest first): {:?}",
                self.viewport_contents(),
                self.cursor_replies.iter().rev().take(8).collect::<Vec<_>>()
            );
            let _ = self.pump(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod evidence_tests {
    use super::*;

    #[test]
    fn prompt_snapshots_stay_in_the_session() {
        let prompt = json!({
            "event":"prompt_end", "pid":42, "cwd":"private", "path":"private",
            "environment":{"EXAMPLE":"private"}, "extra":"private"
        });
        let marker = json!({"event":"prompt_end","pid":42});
        assert_eq!(diagnostic_event(&prompt).as_ref(), &marker);
        let buffer = json!({"event":"buffer","line":"git sw","cursor":6});
        let events = VecDeque::from([prompt, buffer.clone(), marker.clone()]);
        let saved = event_evidence(&events).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&saved).unwrap(),
            json!([marker, buffer, marker])
        );
        assert_eq!(events[0]["environment"]["EXAMPLE"], "private");
        let invalid = json!({"event":"prompt_end","pid":"private"});
        assert!(diagnostic_event(&invalid)["pid"].is_null());
    }
}

#[cfg(test)]
mod opening_tests {
    use super::*;

    #[test]
    fn virtual_observer_replies_once_after_cpr_across_every_split() {
        let mut input = ConptyOpening::OPEN.to_vec();
        input.extend_from_slice(b"shell>\x1b[c");
        for i in 0..=input.len() {
            for j in i..=input.len() {
                let mut opening = ConptyOpening::default();
                let mut decoder = Decoder::new(String::new());
                let mut replies = Vec::new();
                let mut display = Vec::new();
                for bytes in [&input[..i], &input[i..j], &input[j..]] {
                    for part in decoder.feed(bytes) {
                        match part {
                            Part::Data(data) => display.extend(data),
                            Part::CursorQuery(false) => replies.extend_from_slice(b"\x1b[1;1R"),
                            _ => panic!("unexpected terminal control"),
                        }
                    }
                    if let Some(reply) = opening.reply(bytes) {
                        replies.extend_from_slice(reply);
                    }
                }
                assert!(opening.matched());
                assert_eq!(replies, b"\x1b[1;1R\x1b[?1;0c");
                assert_eq!(display, b"\x1b[1t\x1b[c\x1b[?1004h\x1b[?9001hshell>\x1b[c");
                assert_eq!(opening.reply(ConptyOpening::OPEN), None);
            }
        }
    }

    #[test]
    fn later_application_queries_and_partial_or_modified_openings_get_no_da1() {
        for i in 0..ConptyOpening::OPEN.len() {
            let mut opening = ConptyOpening::default();
            assert_eq!(opening.reply(&ConptyOpening::OPEN[..i]), None);
            assert!(!opening.matched());
            assert_eq!(opening.reply(b"x"), None);
            assert_eq!(opening.reply(ConptyOpening::OPEN), None);
            assert!(!opening.matched());
        }
        let mut opening = ConptyOpening::default();
        assert_eq!(opening.reply(b"\x1b[c"), None);
        assert_eq!(opening.reply(ConptyOpening::OPEN), None);
    }
}

#[cfg(all(test, windows))]
mod native_observation_tests {
    use super::*;

    struct OwnedFixture(Harness);
    impl Drop for OwnedFixture {
        fn drop(&mut self) {
            let _ = self.0.session.child.kill();
            let _ = self.0.session.child.wait();
        }
    }

    fn wait_live(h: &mut Harness, marker: &str) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let native = h.native.as_ref().context("native DLL not configured")?;
            let (screen, replies) = {
                let mut native = native.lock().unwrap();
                (native.snapshot()?, native.replies()?)
            };
            // Deliberately service replies without consuming observation events.
            for reply in replies {
                h.session.writer.write_all(&reply)?;
            }
            h.session.writer.flush()?;
            if screen.contains(marker) {
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "fixture did not print {marker}: {screen}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[ignore = "requires the frozen CI native DLL and digest"]
    fn native_snapshot_cannot_outrun_its_observation_timestamp() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut environment = BTreeMap::from([("BLUEBERRY_NATIVE_OVERLAY".into(), "4".into())]);
        inherit_native_observer_environment(&mut environment);
        let mut fixture = OwnedFixture(Harness::start(&pty::default_shell(), &[
            "-NoLogo".into(), "-NoProfile".into(), "-Command".into(),
            "[Console]::Write('BEFORE'); $null=[Console]::ReadLine(); [Console]::Write('AFTER'); $null=[Console]::ReadLine()".into()
        ], directory.path(), &environment, String::new())?);
        let h = &mut fixture.0;
        wait_live(h, "BEFORE")?;
        h.send_text("go")?;
        h.send(b"\r")?;
        wait_live(h, "AFTER")?;
        ensure!(
            h.observed_viewport()?.is_empty(),
            "unconsumed future output became a measured viewport"
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            h.pump(Duration::from_millis(50))?;
            let screen = h.observed_viewport()?;
            if screen.contains("BEFORE") {
                ensure!(
                    !screen.contains("AFTER"),
                    "later snapshot was paired with earlier timestamp"
                );
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "BEFORE observation missing");
        }
    }
}
impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.session.child.kill();
    }
}

struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        if let Ok(entries) = std::fs::read_dir(&self.0) {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn stats(values: &[f64]) -> Value {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    json!({"samples":values,"median":(sorted[(sorted.len()-1)/2]+sorted[sorted.len()/2])/2.0,"p95":sorted[((sorted.len() as f64*0.95).ceil() as usize).saturating_sub(1)],"unit":"ms"})
}

pub fn run(shell: &Path, iterations: u16, no_profile: bool) -> Result<Value> {
    run_with_adapter(shell, iterations, no_profile, None)
}

pub fn run_with_adapter(
    shell: &Path,
    iterations: u16,
    no_profile: bool,
    adapter_script: Option<&Path>,
) -> Result<Value> {
    let directory = std::env::temp_dir().join(format!("blueberry-probe-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory)?;
    let temporary = Temporary(directory);
    let integration = match adapter_script {
        Some(path) => path.to_path_buf(),
        None => pty::ensure_integration(&temporary.0)?,
    };
    let adapter_source = adapter_script
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "embedded".to_owned());
    let profile_mode = if no_profile {
        "no_profile"
    } else {
        "with_profile"
    };
    let edit_path = temporary.0.join("edit.json");
    let cwd = std::env::current_dir()?;
    let token = uuid::Uuid::new_v4().to_string();
    let mut env = BTreeMap::from([
        ("BLUEBERRY_TOKEN".into(), token.clone()),
        (
            "BLUEBERRY_EDIT_PATH".into(),
            edit_path.to_string_lossy().into(),
        ),
        ("BLUEBERRY_ACTIVE".into(), "1".into()),
        ("BLUEBERRY_NO_HISTORY".into(), "1".into()),
        ("ISTERM".into(), "1".into()),
        ("TERM".into(), "xterm-256color".into()),
    ]);
    env.extend(pty::key_environment(&crate::config::KeyBindings::default()));
    let mut baseline = Vec::new();
    let mut integrated = Vec::new();
    let mut queries = Vec::new();
    let mut baseline_input = Vec::new();
    let mut integrated_input = Vec::new();
    let mut psreadline_versions = Vec::new();
    let mut shell_versions = Vec::new();
    let mut json_initialization = Vec::new();
    let baseline_module_import = std::env::var("BLUEBERRY_TEST_PSREADLINE_MODULE")
        .ok()
        .filter(|path| !path.is_empty())
        .map(|path| {
            let quoted = path.replace('\'', "''");
            format!(
                "Import-Module '{quoted}' -Force -ErrorAction Stop; if ((Get-Module PSReadLine).ModuleBase -ine (Split-Path -LiteralPath '{quoted}')) {{ throw 'Unexpected baseline PSReadLine version' }}; "
            )
        })
        .unwrap_or_default();
    let timeout = Duration::from_secs(20);
    for iteration in 0..iterations {
        // Alternate order to reduce systematic warm-cache ordering bias.
        for adapted in if iteration % 2 == 0 {
            [false, true]
        } else {
            [true, false]
        } {
            let args = if adapted {
                pty::shell_args(&integration, no_profile)
            } else {
                let frame = format!("\x1b]7776;{token};{{\"event\":\"prompt_end\"}}\x07");
                let mut args = vec!["-NoLogo".into(), "-NoExit".into()];
                if no_profile {
                    args.push("-NoProfile".into());
                }
                args.extend([
                    "-Command".into(),
                    format!(
                        "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); [Console]::InputEncoding = [Text.UTF8Encoding]::new($false); {baseline_module_import}Import-Module PSReadLine; Set-PSReadLineOption -HistorySaveStyle SaveNothing; $global:__blueberry_original_prompt = $ExecutionContext.InvokeCommand.GetCommand('Prompt', [System.Management.Automation.CommandTypes]::Function); $global:__blueberry_original_prompt = if ($null -eq $global:__blueberry_original_prompt) {{ {{ 'PS> ' }} }} else {{ $global:__blueberry_original_prompt.ScriptBlock }}; function global:prompt {{ $promptState = & {{ param($savedLastExitCode) try {{ $originalOutput = @(& $global:__blueberry_original_prompt); [pscustomobject]@{{ output = $originalOutput; error = $null; lastExitCode = $savedLastExitCode }} }} catch {{ [pscustomobject]@{{ output = @(); error = $_; lastExitCode = $savedLastExitCode }} }} }} ($ExecutionContext.SessionState.PSVariable.GetValue('global:LASTEXITCODE')); [Console]::Write('{}'); $global:LASTEXITCODE = $promptState.lastExitCode; if ($null -ne $promptState.error) {{ throw $promptState.error }}; return $promptState.output }}",
                        frame.replace('\'', "''")
                    ),
                ]);
                args
            };
            let started = Instant::now();
            let mut harness = Harness::start(shell, &args, &cwd, &env, token.clone())?;
            harness.event("prompt_end", timeout)?;
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            harness.send(b"BLUEBERRY_INPUT_READY")?;
            harness.wait_text("BLUEBERRY_INPUT_READY", timeout)?;
            let input_elapsed = started.elapsed().as_secs_f64() * 1000.0;
            if !adapted {
                baseline.push(elapsed);
                baseline_input.push(input_elapsed);
                harness.stop()?;
                continue;
            }
            integrated.push(elapsed);
            integrated_input.push(input_elapsed);
            let capabilities = harness
                .capabilities()
                .context("missing adapter capabilities")?;
            psreadline_versions.push(
                capabilities["psreadline_version"]
                    .as_str()
                    .context("missing PSReadLine version")?
                    .to_owned(),
            );
            shell_versions.push(
                capabilities["shell_version"]
                    .as_str()
                    .context("missing PowerShell version")?
                    .to_owned(),
            );
            json_initialization.push(
                capabilities["json_initialization_ms"]
                    .as_f64()
                    .context("missing adapter JSON initialization timing")?,
            );
            harness.send(b"\x1b[24~s")?;
            let initial = harness.event("buffer", timeout)?;
            let initial_line = initial["line"].as_str().context("missing initial line")?;
            std::fs::write(
                &edit_path,
                serde_json::to_vec(
                    &json!({"expectedLine":initial_line,"expectedCursor":initial["cursor"],"start":0,"length":initial_line.encode_utf16().count(),"text":"gi"}),
                )?,
            )?;
            harness.send(b"\x1b[24~a")?;
            let buffer = harness.event("buffer", timeout)?;
            ensure!(
                buffer["line"] == "gi" && buffer["cursor"] == 2,
                "Unexpected buffer: {buffer}"
            );
            for _ in 0..10 {
                let started = Instant::now();
                harness.send(b"\x1b[24~s")?;
                harness.event("buffer", timeout)?;
                queries.push(started.elapsed().as_secs_f64() * 1000.0);
            }
            std::fs::write(
                &edit_path,
                serde_json::to_vec(
                    &json!({"expectedLine":"gi","expectedCursor":2,"start":0,"length":2,"text":"git"}),
                )?,
            )?;
            harness.send(b"\x1b[24~a")?;
            let buffer = harness.event("buffer", timeout)?;
            ensure!(
                buffer["line"] == "git",
                "Acceptance did not replace the buffer: {buffer}"
            );
            let mut command_count = 0;
            loop {
                harness.send(b"\x1b[24~c")?;
                let commands = harness.event("commands", timeout)?;
                command_count += commands["commands"].as_array().map_or(0, Vec::len);
                if commands["complete"] == true || commands["snapshot"].is_null() {
                    break;
                }
            }
            ensure!(command_count > 0, "No loaded commands");
            // Clearing and executing proves protocol keys did not become command text.
            std::fs::write(
                &edit_path,
                serde_json::to_vec(
                    &json!({"expectedLine":"git","expectedCursor":3,"start":0,"length":3,"text":"Write-Output BLUEBERRY_PROBE_OK"}),
                )?,
            )?;
            harness.send(b"\x1b[24~a")?;
            harness.event("buffer", timeout)?;
            harness.send(b"\r")?;
            harness.event("execute", timeout)?;
            harness.event("prompt_end", timeout)?;
            harness.wait_line("BLUEBERRY_PROBE_OK", timeout)?;
            harness.stop()?;
        }
    }
    let index_started = Instant::now();
    let index = CommandIndex::discover();
    let index_ms = index_started.elapsed().as_secs_f64() * 1000.0;
    let mut lookups = Vec::new();
    for _ in 0..100 {
        let started = Instant::now();
        let result = index.complete("gi", 2, &cwd, 100);
        std::hint::black_box(result);
        lookups.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    let deltas: Vec<f64> = integrated
        .iter()
        .zip(&baseline)
        .map(|(a, b)| a - b)
        .collect();
    let input_deltas: Vec<f64> = integrated_input
        .iter()
        .zip(&baseline_input)
        .map(|(a, b)| a - b)
        .collect();
    let executable_sha256 = crate::metrics::executable_sha256(&std::env::current_exe()?)?;
    Ok(json!({
        "schema":2,"build":if cfg!(debug_assertions) {"debug"} else {"release"},
        "executable_sha256":executable_sha256,
        "platform":std::env::consts::OS,"arch":std::env::consts::ARCH,
        "shell":shell,"adapter_source":adapter_source,"profile_mode":profile_mode,
        "shell_versions":shell_versions,"psreadline_versions":psreadline_versions,
        "json_initialization_ms":stats(&json_initialization),
        "no_profile":no_profile,"iterations":iterations,
        "public_keys": "default keys, identical JSON and startup environment as the host",
        "method":"Alternating fresh ConPTY pwsh processes; UTF-8 console and history saving disabled in both cases. The baseline wraps the profile's existing prompt and emits a controlled marker after its output; the adapter source is reported above. Prompt marker timestamp, not first visible frame. OS caches are not cleared. Query timings include PSReadLine + OSC + ConPTY roundtrip. This does not measure outer-host rendering or RSS.",
        "baseline_prompt":stats(&baseline),"adapter_prompt":stats(&integrated),
        "baseline_first_input_echo":stats(&baseline_input),"adapter_first_input_echo":stats(&integrated_input),
        "paired_first_input_delta":stats(&input_deltas),
        "paired_adapter_delta":stats(&deltas),"buffer_query_roundtrip":stats(&queries),
        "command_index_build_ms":index_ms,"command_count":index.len(),"root_lookup":stats(&lookups),
        "verified":["PSReadLine real buffer","validated replacement gi -> git","loaded shell commands","execute -> next prompt"]
    }))
}

#[cfg(test)]
mod completed_frame_tests {
    use super::CompletedFrames;

    #[test]
    fn split_output_never_publishes_a_partially_scrolled_menu() {
        let first = b"\x1b[1;1Hselected old\x1b]1337;BlueberryFrame\x07";
        let next = b"\x1b[1;1Hselected new\x1b]1337;BlueberryFrame\x07";
        for split in 0..next.len() {
            let mut parser = vt100::Parser::new(5, 40, 0);
            let mut frames = CompletedFrames::default();
            frames.process(&mut parser, first);
            frames.process(&mut parser, &next[..split]);
            assert_eq!(frames.sequence, 1);
            assert_eq!(frames.screen.as_ref().unwrap().contents(), "selected old");
            for byte in &next[split..] {
                frames.process(&mut parser, &[*byte]);
            }
            assert_eq!(frames.sequence, 2);
            assert_eq!(frames.screen.as_ref().unwrap().contents(), "selected new");
        }
    }

    #[test]
    fn later_partial_frame_in_same_read_does_not_replace_completed_frame() {
        let mut parser = vt100::Parser::new(5, 40, 0);
        let mut frames = CompletedFrames::default();
        frames.process(
            &mut parser,
            b"\x1b[1;1Hcomplete\x1b]1337;BlueberryFrame\x07\x1b[1;1Hpartial!",
        );
        assert_eq!(frames.screen.as_ref().unwrap().contents(), "complete");
        assert_eq!(parser.screen().contents(), "partial!");
    }
}
