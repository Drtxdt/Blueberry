//! Default Windows inherited-console host. PSReadLine is the sole input reader
//! and console writer. This service reuses the nested host's completion worker.
use super::*;
include!(concat!(env!("OUT_DIR"), "/direct-diagnostics.rs"));
use anyhow::{bail, ensure};
use std::{
    os::windows::io::{AsHandle, AsRawHandle},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

// Native foreground programs enable processed console input. Ctrl+C then
// broadcasts a control event to every attached process, including this
// supervisor. The shell and foreground child must handle it, while the host
// stays alive to preserve its pipe and the child Job. Register a callback,
// not SetConsoleCtrlHandler(NULL, TRUE): the latter's ignore flag is inherited
// and would prevent newly spawned programs from receiving Ctrl+C.
struct ConsoleInterruptGuard;
unsafe extern "system" fn handle_console_interrupt(event: u32) -> i32 {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    i32::from(matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT))
}
impl ConsoleInterruptGuard {
    fn install() -> Result<Self> {
        let installed = unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(
                Some(handle_console_interrupt),
                1,
            )
        };
        if installed == 0 {
            return Err(std::io::Error::last_os_error())
                .context("protect direct console supervisor");
        }
        Ok(Self)
    }
}
impl Drop for ConsoleInterruptGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(
                Some(handle_console_interrupt),
                0,
            );
        }
    }
}

fn command_batch_matches(
    value: &Value,
    session: Option<u64>,
    snapshot: Option<&str>,
    offset: u64,
    complete: bool,
) -> bool {
    !complete
        && session.is_some()
        && session == value["session"].as_u64()
        && snapshot.is_some()
        && snapshot == value["snapshot"].as_str()
        && value["offset"].as_u64() == Some(offset)
        && value["error"].is_null()
}

/// Keep a query and its visible frame separate: asynchronous results must not
/// change which candidate an acceptance request identifies.
struct Session {
    presented_frame: Option<u64>,
    manual: bool,
    searching: bool,
    revision: u64,
    line: String,
    cursor: usize,
    width: u16,
    rows: usize,
    available_rows: Option<usize>,
    last_completion: Option<Arc<Completion>>,
    frame: u64,
    visible: std::collections::VecDeque<(u64, String, Candidate, Arc<Completion>)>,
    accepting: bool,
    selected: usize,
    selected_id: Option<String>,
    selection: crate::selection::SelectionState,
    cwd: PathBuf,
    ui: Option<Workbench>,
    filter: Option<(crate::menu_filter::Filter, Arc<Completion>)>,
    high_surrogate: Option<u16>,
    values_requested: u64,
    history_pending: bool,
    history_partial: bool,
    details: bool,
    detail_page: usize,
}
use crate::workbench::Workbench;

const MAX_ARROW_STEPS: u64 = 32;

// Optional clocks from the editor share the supervisor's QPC timebase.
// Older editors send only confirmed_qpc. Ignore incomplete or stale pairs.
fn query_layout_ticks(
    request: &serde_json::Value,
    confirmed: i64,
    dispatched: i64,
) -> Option<(i64, i64)> {
    let start = request["layout_start_qpc"].as_i64()?;
    let end = request["layout_end_qpc"].as_i64()?;
    (confirmed <= start && start <= end && end <= dispatched).then_some((start, end))
}

// The five slots are the fixed GetEditorTracePoints v1 order. Only accept
// a complete native edit in the current query. Stage names never come from
// the request, and a malformed diagnostic cannot block completion.
fn query_editor_ticks(request: &Value, confirmed: i64) -> Option<[i64; 5]> {
    if request["event"] != "query" {
        return None;
    }
    let [enter, begin, last, dispatch, complete] = request["editor_qpc"].as_array()?.as_slice()
    else {
        return None;
    };
    let first = request["first_key_qpc"].as_i64()?;
    let ticks = [
        enter.as_i64()?,
        begin.as_i64()?,
        last.as_i64()?,
        dispatch.as_i64()?,
        complete.as_i64()?,
    ];
    (ticks[0] > 0
        && ticks[0] <= ticks[1]
        && ticks[1] <= first
        && first <= ticks[2]
        && ticks[2] <= ticks[3]
        && ticks[3] <= ticks[4]
        && ticks[4] <= confirmed)
        .then_some(ticks)
}

// Optional worker clocks accompany a complete v1 dispatch. A buffered
// key without a fresh worker observation has no separate read interval.
fn query_read_ticks(request: &Value, begin: i64) -> Option<[i64; 2]> {
    let [decoded, drained] = request["read_qpc"].as_array()?.as_slice() else {
        return None;
    };
    let decoded = decoded.as_i64()?;
    let drained = drained.as_i64()?;
    let first = request["first_key_qpc"].as_i64()?;
    (begin <= decoded && decoded <= drained && drained <= first).then_some([decoded, drained])
}

// Bound automatic refresh traffic *before* it fills the pipe. The bridge
// already keeps only the newest pending list, but cannot do that until it
// has read and decoded every preceding frame. Never hold control messages.
#[derive(Default)]
struct RefreshQueue {
    pending: Option<PendingRefresh>,
}

struct PendingRefresh {
    revision: u64,
    deadline: Instant,
    event: HostEvent,
    reason: RefreshDelay,
}

enum RefreshDelay {
    Loading,
    Acknowledgement,
}

impl RefreshQueue {
    fn congested(session: &Session) -> bool {
        // Let the first two selectable frames through immediately. A new
        // query clears visible, even if the old editor never acknowledged it.
        session
            .visible
            .iter()
            .rev()
            .nth(1)
            .is_some_and(|frame| session.presented_frame.is_none_or(|id| frame.0 > id))
    }

    fn defer(&mut self, session: &Session, event: HostEvent) {
        // A missing acknowledgement (e.g. a failed paint) must not strand
        // the final result. Replacements never extend the original deadline.
        let deadline = self.pending.as_ref().map_or_else(
            || Instant::now() + Duration::from_millis(32),
            |pending| pending.deadline,
        );
        self.pending = Some(PendingRefresh {
            revision: session.revision,
            deadline,
            event,
            reason: RefreshDelay::Acknowledgement,
        });
    }

    // A fast provider can finish while the editor is still drawing the
    // one-line loading message. Give only that initial, unselectable row a
    // short deadline. A result, diagnostic or control event wakes recv_timeout
    // immediately. Repeated progress updates share the original deadline.
    fn initial_frame(
        &mut self,
        session: &Session,
        revision: u64,
        completion: Completion,
        queued: Instant,
    ) -> Option<Completion> {
        let previous = self.pending.take();
        if session.manual
            || session.searching
            || session.last_completion.is_some()
            || !completion.pending
            || completion.error.is_some()
            || !completion.candidates.is_empty()
        {
            return Some(completion);
        }
        let deadline = previous.map_or(queued + Duration::from_millis(2), |p| p.deadline);
        self.pending = Some(PendingRefresh {
            revision: session.revision,
            deadline,
            event: HostEvent::Completion(revision, completion, queued),
            reason: RefreshDelay::Loading,
        });
        None
    }

    fn receive(
        &mut self,
        session: &Session,
        rx: &mpsc::Receiver<HostEvent>,
    ) -> (Option<HostEvent>, bool) {
        if let Some(pending) = &self.pending {
            if pending.revision != session.revision || session.accepting {
                self.pending = None;
            } else {
                let remaining = pending.deadline.saturating_duration_since(Instant::now());
                let wait = match pending.reason {
                    RefreshDelay::Loading => true,
                    RefreshDelay::Acknowledgement => Self::congested(session),
                };
                if !remaining.is_zero() && wait {
                    match rx.recv_timeout(remaining) {
                        Ok(event) => return (Some(event), false),
                        Err(mpsc::RecvTimeoutError::Disconnected) => return (None, false),
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
                return (self.pending.take().map(|p| p.event), true);
            }
        }
        (rx.recv().ok(), false)
    }
}

impl Session {
    fn can_batch_arrows(&self, settings: &Config) -> bool {
        !self.manual
            && !self.searching
            && !self.details
            && self.ui.is_none()
            && self.filter.is_none()
            && settings.completion.boundary != config::Boundary::Exit
    }

    fn new() -> Self {
        Self {
            presented_frame: None,
            manual: false,
            searching: false,
            revision: 0,
            line: String::new(),
            cursor: 0,
            width: 120,
            rows: 30,
            available_rows: None,
            last_completion: None,
            frame: 0,
            visible: Default::default(),
            accepting: false,
            selected: 0,
            selected_id: None,
            selection: Default::default(),
            cwd: PathBuf::new(),
            ui: None,
            filter: None,
            high_surrogate: None,
            values_requested: 0,
            history_pending: false,
            history_partial: false,
            details: false,
            detail_page: 0,
        }
    }
    fn query(&mut self, value: &Value) -> Result<()> {
        let revision = value["revision"].as_u64().context("missing revision")?;
        ensure!(revision > self.revision, "stale query revision");
        let line = value["line"].as_str().context("missing confirmed line")?;
        let cursor16 = value["cursor"]
            .as_u64()
            .context("missing confirmed cursor")?;
        let cursor =
            protocol::utf16_to_byte(line, cursor16 as usize).context("invalid UTF-16 cursor")?;
        self.detail_page = 0;
        self.filter = None;
        self.high_surrogate = None;
        self.manual = value["manual"] == true;
        self.searching = value["searching"] == true;
        self.revision = revision;
        self.line = line.into();
        self.cursor = cursor;
        self.geometry(value);
        self.last_completion = None;
        self.visible.clear();
        self.accepting = false;
        self.selected = 0;
        self.selected_id = None;
        self.selection.reset();
        Ok(())
    }
    fn geometry(&mut self, value: &Value) {
        self.width = value["width"]
            .as_u64()
            .unwrap_or(self.width.into())
            .clamp(1, 512) as u16;
        self.rows = value["rows"]
            .as_u64()
            .unwrap_or(self.rows as u64)
            .clamp(1, 512) as usize;
        if let Some(rows) = value["available_rows"].as_u64() {
            self.available_rows = Some(rows.min(self.rows as u64) as usize);
        }
    }
    fn layout(&mut self, value: &Value, settings: &Config, token: &str) -> Option<Value> {
        let revision = value["revision"].as_u64()?;
        if revision <= self.revision
            || value["line"].as_str() != Some(&self.line)
            || value["cursor"].as_u64().map(|v| v as usize)
                != protocol::byte_to_utf16(&self.line, self.cursor)
        {
            return None;
        }
        self.revision = revision;
        self.geometry(value);
        Some(match self.last_completion.clone() {
            Some(completion) => self.paint_snapshot(completion, settings, token),
            None => self.clear_frame(token),
        })
    }
    fn render(&mut self, mut completion: Completion, settings: &Config, token: &str) -> Value {
        if self.ui.is_none() {
            self.selected = self.selection.refresh(
                self.last_completion.as_deref(),
                self.selected,
                &mut completion,
            );
        } else if let Some(ui) = self.ui.as_mut() {
            self.selected = ui.refreshed_selection(
                self.last_completion.as_deref(),
                self.selected,
                &mut completion,
            );
        }
        self.selected = self
            .selected
            .min(completion.candidates.len().saturating_sub(1));
        // Visible-frame validation and later layout reuse the same immutable
        // snapshot. Keep candidate strings once, after selection has resolved
        // any incomplete refresh; accepted frames never observe later mutation.
        self.paint_snapshot(Arc::new(completion), settings, token)
    }
    // Navigation changes only the focus. Reuse the immutable list even when
    // the user pages rapidly through a large set of project values.
    fn paint_snapshot(
        &mut self,
        completion: Arc<Completion>,
        settings: &Config,
        token: &str,
    ) -> Value {
        self.frame += 1;
        let candidate = completion.candidates.get(self.selected);
        let id = candidate
            .map(|c| c.identity().to_owned())
            .unwrap_or_default();
        let tail_rows = tail_rows(&self.line[self.cursor..], self.width);
        let form = self
            .ui
            .as_ref()
            .and_then(|ui| ui.form_view(&completion.candidates, self.selected));
        let help = if self.details && self.ui.is_none() {
            crate::inspect::extra(
                &self.line,
                self.cursor,
                candidate,
                settings.english(&self.line),
                blueberry_cli::Shell::Pwsh,
            )
        } else {
            None
        };
        let menu = crate::menu::render_with_state(
            &completion.candidates,
            self.selected,
            self.ui
                .as_ref()
                .and_then(Workbench::query)
                .or_else(|| self.filter.as_ref().map(|(f, _)| f.text.as_str()))
                .unwrap_or(&self.line[..self.cursor]),
            self.width.saturating_sub(1),
            settings,
            crate::menu::MenuState {
                command: &self.line,
                form: form.as_ref(),
                workbench: self.ui.is_some(),
                incomplete: completion.pending,
                details: self.details,
                detail_page: self.detail_page,
                context_help: help.as_deref(),
                searching: self.searching,
                diagnostic: self
                    .ui
                    .as_ref()
                    .and_then(|ui| ui.error.as_deref())
                    .or(completion.error.as_deref())
                    .or_else(|| {
                        ((self.manual || !self.line.trim().is_empty())
                            && !completion.pending
                            && completion.candidates.is_empty()
                            && completion.argument_hint.is_empty())
                        .then_some("没有匹配的候选")
                    }),
                argument_hint: Some(&completion.argument_hint),
            },
            self.available_rows
                .unwrap_or_else(|| self.rows.saturating_sub(tail_rows + 2))
                .min(12),
        );
        if let Some(candidate) = candidate.cloned() {
            self.visible
                .push_back((self.frame, id.clone(), candidate, completion.clone()));
            // Preserve the editor's acknowledged frame while discovery can
            // publish many newer frames. Bound unacknowledged traffic too.
            while self.visible.len() > 4096 {
                let discard = usize::from(
                    self.visible
                        .front()
                        .is_some_and(|f| Some(f.0) == self.presented_frame),
                );
                self.visible.remove(discard);
            }
        }
        self.selected_id = (!id.is_empty()).then_some(id.clone());
        self.last_completion = Some(completion.clone());
        let boundary =
            if self.ui.is_none() && settings.completion.boundary == config::Boundary::Exit {
                match (
                    self.selected == 0,
                    self.selected + 1 == completion.candidates.len(),
                ) {
                    (true, true) => "both",
                    (true, false) => "up",
                    (false, true) => "down",
                    _ => "",
                }
            } else {
                ""
            };
        let mut frame = json!({"kind":"frame", "token":token, "revision":self.revision, "frame_id":self.frame,"exit_edge":boundary,
            "candidate_id":id, "expected_line":self.line, "expected_cursor":protocol::byte_to_utf16(&self.line,self.cursor),
            "lines":menu.lines, "width":menu.width, "tail_rows":tail_rows, "incomplete":completion.incomplete,
            "columns":self.width,"available_rows":self.available_rows,
            "interaction":if self.filter.is_some() {"filter"} else if self.ui.as_ref().is_some_and(|ui|ui.form.is_some()) {"form"} else if self.ui.is_some() {"hub"} else {"completion"}});
        if self.can_batch_arrows(settings) && !id.is_empty() {
            frame["arrow_limit"] = MAX_ARROW_STEPS.into();
        }
        frame
    }
    fn presented(&mut self, value: &Value) {
        if value["revision"].as_u64() != Some(self.revision) {
            return;
        }
        if let Some(id) = value["frame_id"].as_u64()
            && self.visible.iter().any(|(frame, identity, _, _)| {
                *frame == id && value["candidate_id"].as_str() == Some(identity)
            })
            && self.presented_frame.is_none_or(|previous| id >= previous)
        {
            self.presented_frame = Some(id);
            self.visible.retain(|(frame, _, _, _)| *frame >= id);
        }
    }
    fn accept(&self, value: &Value, token: &str) -> Option<Value> {
        if self.ui.is_some() {
            return None;
        }
        let requested_frame = value["frame_id"].as_u64()?;
        let (frame, identity, candidate, completion) = self
            .visible
            .iter()
            .find(|(frame, _, _, _)| *frame == requested_frame)?;
        if value["revision"].as_u64()? != self.revision
            || value["frame_id"].as_u64()? != *frame
            || value["candidate_id"].as_str()? != identity
            || value["line"].as_str()? != self.line
            || value["cursor"].as_u64()? as usize
                != protocol::byte_to_utf16(&self.line, self.cursor)?
        {
            return None;
        }
        let range = candidate.replacement.unwrap_or(crate::model::Replacement {
            start: completion.replace_start,
            end: completion.replace_end,
        });
        if range.end < range.start {
            return None;
        }
        let start = protocol::byte_to_utf16(&self.line, range.start)?;
        let end = protocol::byte_to_utf16(&self.line, range.end)?;
        let mut text = candidate.insert_text.clone();
        let inside =
            crate::paths::close_directory_quote(candidate.kind, &mut text, &self.line[range.end..]);
        if !inside && candidate.append_space && range.end == self.line.len() && !text.ends_with(' ')
        {
            text.push(' ');
        }
        Some(
            json!({"kind":"edit", "token":token, "revision":self.revision, "frame_id":frame,
            "candidate_id":identity,"expected_line":self.line,"expected_cursor":value["cursor"],
            "start":start,"length":end-start,"text":text,"cursor_back":u8::from(inside)}),
        )
    }
    fn clear_frame(&self, token: &str) -> Value {
        json!({"kind":"clear","token":token,"revision":self.revision,"expected_line":self.line,
            "expected_cursor":protocol::byte_to_utf16(&self.line,self.cursor)})
    }
    fn edit_command(&mut self, text: String, token: &str) -> Value {
        let patch = self.ui.take().and_then(|ui| ui.patch);
        self.edit_patch(patch, text, token)
    }
    fn edit_patch(
        &mut self,
        patch: Option<crate::command::TextEdit>,
        text: String,
        token: &str,
    ) -> Value {
        self.accepting = true;
        let finish_line = patch
            .as_ref()
            .is_some_and(|e| e.range.start == e.range.end && e.range.end < self.line.len());
        let (start, end, text) = match patch {
            Some(edit) => (edit.range.start, edit.range.end, edit.text),
            _ => (0, self.line.len(), text),
        };
        json!({"kind":"edit","token":token,"revision":self.revision,"expected_line":self.line,
            "expected_cursor":protocol::byte_to_utf16(&self.line,self.cursor),"start":self.line[..start].encode_utf16().count(),"length":self.line[start..end].encode_utf16().count(),"text":text,"finish_line":u8::from(finish_line)})
    }
    fn refresh_hub(&mut self, settings: &Config, token: &str, history: &[String]) -> Value {
        let ui = self.ui.as_mut().expect("active workbench");
        let completion = ui.completion(
            settings,
            &self.line,
            self.cursor,
            history,
            self.history_pending,
            self.history_partial,
        );
        self.render(completion, settings, token)
    }
    fn request_values(
        &mut self,
        tx: SyncSender<HostEvent>,
        environment: Arc<BTreeMap<String, String>>,
    ) {
        let Some(ui) = &self.ui else {
            return;
        };
        let Some(field) = ui
            .form
            .as_ref()
            .and_then(|form| form.current())
            .filter(|f| f.needs_values())
        else {
            return;
        };
        let generation = ui.generation;
        let cwd = self.cwd.clone();
        if generation == self.values_requested {
            return;
        }
        self.values_requested = generation;
        let field = field.clone();
        let context = ui.form.as_ref().unwrap().provider_context();
        let definition = ui
            .catalog
            .as_ref()
            .and_then(|c| c.sources.get(&field.source))
            .cloned();
        thread::spawn(move || {
            let started = Instant::now();
            let values = crate::hub::parameter_suggestions_in(
                &field,
                &context,
                &cwd,
                &environment,
                definition.as_ref(),
            );
            let _ = tx.send(HostEvent::FormValues(
                generation,
                field.name,
                values,
                started.elapsed(),
                cwd,
                environment,
            ));
        });
    }
    fn scroll_help(&mut self, key: &str, candidate: Option<&Candidate>, settings: &Config) -> bool {
        if !self.details || !matches!(key, "PageDown" | "PageUp") {
            self.detail_page = 0;
            return false;
        }
        let extra = if self.ui.is_none() {
            crate::inspect::extra(
                &self.line,
                self.cursor,
                candidate,
                settings.english(&self.line),
                blueberry_cli::Shell::Pwsh,
            )
        } else {
            None
        };
        let max = candidate.map_or(0, |c| {
            crate::menu::expanded_lines_for(
                c,
                (self.width as usize).clamp(1, 100),
                extra.as_deref(),
                settings.english(&self.line),
            )
            .len()
            .saturating_sub(1)
                / 3
        });
        self.detail_page = if key == "PageUp" {
            self.detail_page.saturating_sub(1)
        } else {
            (self.detail_page + 1).min(max)
        };
        true
    }
    fn ui_key(
        &mut self,
        value: &Value,
        settings: &Config,
        token: &str,
        history: &[String],
        shell: (&BTreeMap<String, String>, &[ShellCommand]),
    ) -> Result<Value> {
        let next = value["revision"].as_u64().context("missing UI revision")?;
        ensure!(
            next > self.revision
                && value["line"].as_str() == Some(&self.line)
                && value["cursor"].as_u64().map(|v| v as usize)
                    == protocol::byte_to_utf16(&self.line, self.cursor),
            "stale workbench edit"
        );
        let seen = value["frame_id"]
            .as_u64()
            .and_then(|id| {
                self.visible.iter().find(|(frame, identity, _, _)| {
                    *frame == id && value["candidate_id"].as_str() == Some(identity)
                })
            })
            .cloned();
        self.revision = next;
        self.selected_id = None;
        let key = value["key"].as_str().unwrap_or("");
        if self.scroll_help(key, seen.as_ref().map(|v| &v.2), settings)
            && let Some(rows) = self.last_completion.clone()
        {
            return Ok(self.paint_snapshot(rows, settings, token));
        }
        if key == "F1" {
            self.details = !self.details;
            if let Some(rows) = self.last_completion.clone() {
                return Ok(self.paint_snapshot(rows, settings, token));
            }
            return Ok(self.refresh_hub(settings, token, history));
        }
        if key == "Escape" || (key == "C" && value["modifiers"].as_u64() == Some(4)) {
            self.ui = None;
            self.filter = None;
            self.visible.clear();
            return Ok(self.clear_frame(token));
        }
        let modifiers = value["modifiers"].as_u64().unwrap_or_default();
        let input = if modifiers & 6 == 0 {
            let unit = value["character_unit"].as_u64().unwrap_or_default() as u16;
            let high = self.high_surrogate.take();
            if (0xd800..=0xdbff).contains(&unit) {
                self.high_surrogate = Some(unit);
                None
            } else {
                char::decode_utf16(high.into_iter().chain([unit]))
                    .flatten()
                    .find(|c| !c.is_control())
            }
        } else {
            None
        };
        if self.ui.is_none() && self.filter.is_none() && modifiers == 4 && matches!(key, "F" | "T")
        {
            if let Some((_, identity, _, all)) = &seen {
                self.selected = all
                    .candidates
                    .iter()
                    .position(|c| c.identity() == identity)
                    .unwrap_or_default();
                self.filter = Some((Default::default(), all.clone()));
            } else {
                return Ok(self.clear_frame(token));
            }
        }
        if let Some((filter, all)) = &mut self.filter {
            let mut error = None;
            let focused = seen.as_ref().map(|v| &v.2);
            match key {
                "Tab" if modifiers & 1 != 0 => {
                    let (_, rows) = self.filter.take().unwrap();
                    self.selected = 0;
                    return Ok(self.paint_snapshot(rows, settings, token));
                }
                "Tab" | "Enter" => {
                    match filter.edit(all, &self.line, focused, settings.completion.append_space) {
                        Ok(edit) => {
                            self.filter = None;
                            return Ok(self.edit_patch(Some(edit), String::new(), token));
                        }
                        Err(e) => error = Some(e.to_string()),
                    }
                }
                "T" if modifiers == 4 => {
                    if let Some(row) = focused {
                        error = filter.toggle(row, &self.line).err().map(|e| e.to_string());
                    }
                }
                "UpArrow" | "DownArrow" | "PageUp" | "PageDown" => {
                    let n = self
                        .last_completion
                        .as_ref()
                        .map_or(0, |c| c.candidates.len());
                    let step = if key.starts_with("Page") {
                        settings.ui.max_rows
                    } else {
                        1
                    };
                    let forward = matches!(key, "DownArrow" | "PageDown");
                    if n > 0 {
                        self.selected = if forward {
                            (self.selected + step).min(n - 1)
                        } else {
                            self.selected.saturating_sub(step)
                        };
                    }
                    self.detail_page = 0;
                }
                _ => {
                    let typed;
                    let op = match key {
                        "Home" => "home",
                        "End" => "end",
                        "LeftArrow" => "left",
                        "RightArrow" => "right",
                        "Backspace" => "delete",
                        "Delete" => "delete_right",
                        "U" if modifiers == 4 => "clear",
                        _ => {
                            typed = input.map(|c| format!("type:{c}")).unwrap_or_default();
                            &typed
                        }
                    };
                    if filter.input(op) && !matches!(op, "home" | "end" | "left" | "right") {
                        self.selected = 0;
                        self.detail_page = 0;
                    }
                }
            }
            let mut result = filter.apply(all, &self.line);
            result.argument_hint = filter.caption();
            if let Some(preview) = filter.preview(
                all,
                &self.line,
                result.candidates.get(self.selected),
                settings.completion.append_space,
            ) {
                result.argument_hint.push_str("  ›  ");
                result.argument_hint.push_str(&preview);
            } else if result.candidates.is_empty() {
                result.argument_hint.push_str("  ·  没有匹配的候选");
            }
            result.error = error;
            result.pending = false;
            result.incomplete = false;
            return Ok(self.paint_snapshot(Arc::new(result), settings, token));
        }
        let ui = self.ui.as_mut().context("no active workbench")?;
        ui.error = None;
        match key {
            "Tab" if value["modifiers"].as_u64().unwrap_or(0) & 1 != 0 => {
                if ui.back() {
                    ui.generation = self.revision;
                }
            }
            "Tab" if ui.fixing() => {
                if let Some((_, _, row, _)) = seen
                    && let Some(command) = ui.confirm_fix(&row)
                {
                    return Ok(self.edit_command(command, token));
                }
            }
            "Tab" if ui.form.is_some() => {
                if let Some(rows) = self.last_completion.as_ref() {
                    ui.complete_field(&rows.candidates, self.selected);
                }
            }
            "Enter" => {
                if ui.form.is_some() {
                    let shown = seen.as_ref().map(|(_, _, candidate, _)| candidate);
                    if let Ok(Some(command)) = ui.advance(&self.cwd, shown) {
                        return Ok(self.edit_command(command, token));
                    }
                    if ui.error.is_none() {
                        ui.generation = self.revision;
                    }
                } else if let Some((_, _, candidate, _)) = seen {
                    match ui.activate(&candidate, shell.0, shell.1, &self.cwd) {
                        Ok(Some(command)) => return Ok(self.edit_command(command, token)),
                        Ok(None) => ui.generation = self.revision,
                        Err(_) => {}
                    }
                } else if self
                    .last_completion
                    .as_ref()
                    .is_some_and(|list| !list.candidates.is_empty())
                {
                    ui.error = Some("候选已更新，请确认高亮项后再按 Enter".into());
                }
            }
            "Backspace" => {
                self.high_surrogate = None;
                ui.query_mut().unwrap().pop();
                self.selected = 0;
            }
            "UpArrow" | "DownArrow" | "PageUp" | "PageDown" => {
                if ui.form.is_some() {
                    if let Some(rows) = self.last_completion.clone() {
                        self.selected = ui.move_form(
                            &rows.candidates,
                            self.selected,
                            matches!(key, "DownArrow" | "PageDown"),
                            matches!(key, "PageUp" | "PageDown").then_some(settings.ui.max_rows),
                        );
                        return Ok(self.paint_snapshot(rows, settings, token));
                    }
                } else if let Some((_, identity, _, completion)) = seen {
                    let count = completion.candidates.len();
                    if count > 0 {
                        let current = completion
                            .candidates
                            .iter()
                            .position(|c| c.identity() == identity)
                            .unwrap_or(0);
                        self.selected = if matches!(key, "PageUp" | "PageDown") {
                            ui.page(current, count, settings.ui.max_rows, key == "PageDown")
                        } else {
                            ui.navigate(current, count, key == "DownArrow")
                        };
                        self.last_completion = Some(completion);
                    }
                }
            }
            _ if input.is_some() => {
                ui.type_text().push(input.unwrap());
                self.selected = 0;
            }
            _ => {}
        }
        Ok(self.refresh_hub(settings, token, history))
    }
    fn navigate(&mut self, value: &Value, settings: &Config, token: &str) -> Result<Value> {
        let steps = match value.get("arrow_steps") {
            None => 1,
            Some(n) => {
                ensure!(
                    self.can_batch_arrows(settings)
                        && matches!(value["key"].as_str(), Some("UpArrow" | "DownArrow"))
                        && value["modifiers"] == 0,
                    "not a repeatable menu key"
                );
                n.as_u64()
                    .filter(|n| (2..=MAX_ARROW_STEPS).contains(n))
                    .context("invalid arrow count")?
            }
        };
        let next = value["revision"]
            .as_u64()
            .context("missing menu revision")?;
        ensure!(
            next > self.revision
                && value["line"].as_str() == Some(&self.line)
                && value["cursor"].as_u64().map(|v| v as usize)
                    == protocol::byte_to_utf16(&self.line, self.cursor),
            "stale menu navigation"
        );
        let id = value["frame_id"].as_u64().context("missing seen frame")?;
        let (_, identity, _, completion) = self
            .visible
            .iter()
            .find(|(frame, identity, _, _)| {
                *frame == id && value["candidate_id"].as_str() == Some(identity)
            })
            .cloned()
            .context("unseen frame")?;
        let current = completion
            .candidates
            .iter()
            .position(|c| c.identity() == identity)
            .context("unseen candidate")?;
        let count = completion.candidates.len();
        self.revision = next;
        self.geometry(value);
        self.selected = if self.scroll_help(
            value["key"].as_str().unwrap_or(""),
            completion.candidates.get(current),
            settings,
        ) {
            current
        } else if value["key"] == "F1" {
            self.details = !self.details;
            current
        } else if value["key"] == "PageDown" || value["key"] == "PageUp" {
            let step = settings
                .ui
                .max_rows
                .min(self.available_rows.unwrap_or(self.rows).saturating_sub(3))
                .max(1);
            if value["key"] == "PageDown" {
                current.saturating_add(step).min(count - 1)
            } else {
                current.saturating_sub(step)
            }
        } else {
            let boundary = if self.ui.is_some() {
                config::Boundary::Wrap
            } else {
                settings.completion.boundary
            };
            // Only the last position is painted, but each queued arrow
            // still applies the configured wrap / wait boundary to the
            // same verified snapshot. Tab must acknowledge the new frame.
            let down = value["key"] == "DownArrow";
            (0..steps).fold(current, |index, _| {
                boundary.step(index, count, down).unwrap_or(index)
            })
        };
        self.selected_id = None;
        if value["key"] != "F1" {
            self.selection.navigated();
        }
        // Navigation refers to a displayed snapshot, which may precede the
        // most recent asynchronous result.
        Ok(self.paint_snapshot(completion, settings, token))
    }
}

// Conservative geometry: start at the actual cursor, allow one wrapping row
// for its unknown column. Newlines and grapheme widths cannot cover right text.
fn tail_rows(tail: &str, width: u16) -> usize {
    let width = usize::from(width).max(1);
    tail.split('\n')
        .map(|line| {
            line.graphemes(true)
                .map(UnicodeWidthStr::width)
                .sum::<usize>()
                .div_ceil(width)
        })
        .sum::<usize>()
        + tail.bytes().filter(|b| *b == b'\n').count()
}

pub fn ensure_bootstrap(directory: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(directory)?;
    let assembly = include_bytes!(concat!(env!("OUT_DIR"), "/direct-bridge.dll"));
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(assembly);
    digest.update(include_bytes!("../shell/direct.ps1"));
    digest.update(include_bytes!("../shell/direct-optional.ps1"));
    let hash = format!("{:x}", digest.finalize());
    let directory = directory.join(format!("direct-{}", &hash[..16]));
    std::fs::create_dir_all(&directory)?;
    let dll = directory.join("direct-bridge.dll");
    crate::editor::install_asset(&dll, assembly)?;
    let script = directory.join("direct.ps1");
    crate::editor::install_asset(
        &script,
        format!("\u{feff}{}", include_str!("../shell/direct.ps1")).as_bytes(),
    )?;
    crate::editor::install_asset(
        &directory.join("direct-optional.ps1"),
        format!("\u{feff}{}", include_str!("../shell/direct-optional.ps1")).as_bytes(),
    )?;
    Ok(script)
}

pub fn run(options: RunOptions) -> Result<u32> {
    run_for_editor(options, None)
}

/// Serve the editor in the existing PowerShell without owning its console or job.
pub fn attach(options: RunOptions, pid: u32) -> Result<u32> {
    ensure!(pid != 0, "missing editor PID");
    run_for_editor(options, Some(pid))
}

fn report_editor_exit(status: std::process::ExitStatus, trace: &Trace) -> u32 {
    let code = status.code().unwrap_or(1) as u32;
    trace.event("direct_editor_exit", None, None, Some(code as usize));
    trace.flush();
    code
}

fn system_discovery_failure(error: anyhow::Error) -> Value {
    // A failure to start the worker has no later completion event.
    json!({"source":"system module export metadata","count":0,"complete":true,"error":error.to_string()})
}

fn run_for_editor(options: RunOptions, attached: Option<u32>) -> Result<u32> {
    ensure!(
        matches!(options.transport, Transport::Pipe),
        "direct host requires pipe transport; OSC is only supported by the nested host"
    );
    let _interrupts = attached
        .is_none()
        .then(ConsoleInterruptGuard::install)
        .transpose()?;
    let trace = options.trace;
    if trace.enabled() {
        trace.point("direct_start", None, None, crate::latency_layers::qpc()?);
    }
    // Construct the owner-only pipe while resolving the verified editor.
    // Join before spawning the child: no connection or authentication race.
    let endpoint = thread::Builder::new()
        .name("blueberry-endpoint".into())
        .spawn(crate::pipe::PipeServer::new_direct)?;
    // On Windows PowerShell, resolving redirected Documents and filtering
    // inherited Core modules costs more than reading the bootstrap. Do it
    // once, in parallel, and use the same ordering for discovery and launch.
    let editor_started = Instant::now();
    let shell = options.shell.clone();
    let version = options.psreadline_version;
    let preparation = attached
        .is_none()
        .then(|| {
            thread::Builder::new()
                .name("blueberry-editor".into())
                .spawn(move || -> Result<_> {
                    let modules = crate::pty::module_search_paths(&shell);
                    let editor = crate::editor::select_with_modules(&shell, version, &modules)?;
                    Ok((modules, editor))
                })
        })
        .transpose()?;
    let configuration_started = Instant::now();
    let settings = config::load(options.config_path.as_deref())?;
    trace.event(
        "direct_config_load",
        None,
        Some(configuration_started.elapsed()),
        None,
    );
    let token = uuid::Uuid::new_v4().to_string();
    let directory = options.data_dir.join(&token);
    std::fs::create_dir_all(&directory)?;
    let resources_started = Instant::now();
    let bootstrap = if attached.is_none() {
        Some(ensure_bootstrap(
            &std::env::temp_dir().join("blueberry-runtime"),
        )?)
    } else {
        None
    };
    trace.event(
        "direct_bootstrap_prepare",
        None,
        Some(resources_started.elapsed()),
        None,
    );
    if attached.is_none() && !options.no_profile {
        crate::setup::show_first_hint(&settings);
    }
    let (mut modules, editor) = if let Some(preparation) = preparation {
        preparation
            .join()
            .map_err(|_| anyhow::anyhow!("editor preparation exited"))??
    } else {
        (Vec::new(), None)
    };
    trace.event(
        "direct_editor_prepare",
        None,
        Some(editor_started.elapsed()),
        None,
    );
    if trace.enabled() {
        trace.point(
            "direct_resources_ready",
            None,
            None,
            crate::latency_layers::qpc()?,
        );
    }

    let mut command = Command::new(&options.shell);
    command.env_remove("BLUEBERRY_DEV_ENTRY");
    if config::development_root().is_some() {
        command.env("BLUEBERRY_DEV_ENTRY", std::env::current_exe()?);
    }
    if settings.quick_fix.observe && !settings.history.is_private() {
        command.env("BLUEBERRY_OBSERVE", "1");
    } else {
        command.env_remove("BLUEBERRY_OBSERVE");
    }
    if settings.history.record && !settings.history.is_private() {
        command.env("BLUEBERRY_RECORD", "1");
    } else {
        command.env_remove("BLUEBERRY_RECORD");
    }
    // These switches belong to this editor only. A parent session cannot
    // enable predictions when the current config did not opt in.
    command.env_remove("BLUEBERRY_INLINE_HISTORY");
    if settings.history.is_private() || settings.history.ignore_psreadline {
        command.env("BLUEBERRY_NO_HISTORY", "1");
    } else if settings.history.inline && settings.trigger.history {
        command.env("BLUEBERRY_INLINE_HISTORY", "1");
    }
    if let Some(editor) = &editor {
        modules.insert(0, editor.module_root.clone());
        command
            .env("BLUEBERRY_EDITOR_MODULE_ROOT", &editor.module_root)
            .env("BLUEBERRY_EDITOR_DLL_SHA256", &editor.dll_sha256);
    }
    command.env("PSModulePath", std::env::join_paths(modules)?);
    let mut pipe = endpoint
        .join()
        .map_err(|_| anyhow::anyhow!("pipe setup worker exited"))??;
    if attached.is_none() && trace.enabled() {
        trace.point(
            "direct_spawn_begin",
            None,
            None,
            crate::latency_layers::qpc()?,
        );
    }
    let mut child = if attached.is_none() {
        Some(
            command
                .args(pty::direct_shell_args(
                    bootstrap.as_deref().context("missing child bootstrap")?,
                    options.no_profile,
                    editor.as_ref().map(|e| e.manifest.as_path()),
                ))
                .env("BLUEBERRY_ACTIVE", "1")
                .env_remove("BLUEBERRY_PROFILE_TRACE")
                .env_remove("BLUEBERRY_PROFILE_HOOK_QPC")
                .env("BLUEBERRY_HOST_MODE", "direct")
                .env("BLUEBERRY_PIPE_NAME", pipe.name())
                .env("BLUEBERRY_TOKEN", &token)
                .env("BLUEBERRY_SESSION_DIR", &directory)
                .env(
                    "BLUEBERRY_DIRECT_TRACE",
                    if trace.enabled() { "1" } else { "0" },
                )
                .envs(pty::key_environment(&settings.keys))
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .context("start inherited-console PowerShell")?,
        )
    } else {
        None
    };
    if attached.is_none() && trace.enabled() {
        trace.point(
            "direct_spawn_return",
            None,
            None,
            crate::latency_layers::qpc()?,
        );
    }
    let _job = child
        .as_ref()
        .map(crate::latency_layers::DirectChildJob::attach)
        .transpose()?;
    if let Some(pid) = attached {
        pipe.set_client_pid(pid);
        let hash = crate::editor::installed_dll_hash(options.psreadline_version)?;
        // Only the launching PowerShell reads this anonymous stdout pipe.
        println!(
            "{}",
            json!({"keys":pty::key_environment(&settings.keys),
            "editor_sha256":hash,"pipe":pipe.name(),"token":token,"session":directory})
        );
        std::io::stdout().flush()?;
    } else if let Some(editor) = child.as_ref() {
        pipe.set_client_pid(editor.id());
    }
    let (tx, rx) = mpsc::sync_channel(256);
    // Process exit and pipe input both wake the dispatcher. No idle timeout
    // is needed merely to check whether the shell is still alive.
    if let Some(editor) = child.as_ref() {
        let process_wait = editor.as_handle().try_clone_to_owned()?;
        let exited = tx.clone();
        thread::spawn(move || {
            unsafe {
                windows_sys::Win32::System::Threading::WaitForSingleObject(
                    process_wait.as_raw_handle(),
                    u32::MAX,
                );
            }
            let _ = exited.send(HostEvent::Eof);
        });
    }
    let worker = Worker::new(
        options.data_dir.join("commands.json"),
        config::specs_dir(&settings, options.config_path.as_deref()),
        directory.join("data-sources.json"),
        tx.clone(),
        trace.clone(),
        crate::powershell_parameters::editor(&options.shell),
    );
    // System-module enumeration may outlive the first edits on a cold
    // machine. Never wait for it or mark the metadata snapshot complete.
    worker.update(|w| w.seed_stock_cmdlets = true);
    let changed = tx.clone();
    crate::hub::on_commands_change(move || {
        let _ = changed.try_send(HostEvent::CommandsChanged);
    });
    let changed = tx.clone();
    crate::packs::on_change(move || {
        let _ = changed.try_send(HostEvent::CommandsChanged);
    });
    let descriptions = Arc::new(settings.descriptions.clone());
    let mut environment = Arc::new(std::env::vars().collect::<BTreeMap<_, _>>());
    let mut session = Session::new();
    let mut last_run: Option<crate::fix::LastRun> = None;
    let mut ready = false;
    let mut automatic = false;
    let journal = (settings.history.record && !settings.history.is_private() && attached.is_none())
        .then(|| {
            blueberry_history::Journal::start(
                config::journal_path(options.config_path.as_deref()),
                uuid::Uuid::new_v4().to_string(),
                settings.workbench.history_limit,
            )
        });
    let learning = (settings.learning.enabled && !settings.history.is_private())
        .then(|| Learning::new(config::statistics_path()));
    let mut pending_learning: Option<(u64, u64, String, PathBuf)> = None;
    let mut history: Vec<String> = Vec::new();
    let mut history_requested = false;
    let mut environment_history: Arc<[String]> = Arc::default();
    let status_writer = crate::status::StatusWriter::new(directory.join("adapter.json"));
    let mut adapter_status = Value::Null;
    let mut active_query: Option<Query> = None;
    let mut command_session = None;
    let mut command_snapshot = CommandSnapshot::default();
    let mut command_offset = 0u64;
    let mut command_snapshot_id: Option<String> = None;
    let mut command_complete = false;
    let mut system_generation = 1u64;
    let mut system_discovery = None;
    let mut refreshes = RefreshQueue::default();
    let served = (|| -> Result<u32> {
        loop {
            if let Some(editor) = child.as_mut()
                && let Some(status) = editor.try_wait()?
            {
                return Ok(report_editor_exit(status, &trace));
            }
            let (event, deferred) = if ready {
                refreshes.receive(&session, &rx)
            } else {
                let message = match pipe.read_json() {
                    Ok(value) => Some(HostEvent::DirectMessage(value, Instant::now())),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => None,
                    Err(_) => Some(HostEvent::Eof),
                };
                (message, false)
            };
            let mut completion_event = None;
            match event {
                Some(HostEvent::DirectMessage(value, arrived)) => {
                    let queue_time = arrived.elapsed();
                    ensure!(
                        value["token"].as_str() == Some(&token),
                        "invalid direct session token"
                    );
                    trace.event(
                        "direct_pipe_received",
                        value["revision"].as_u64(),
                        None,
                        None,
                    );
                    trace.flush();
                    trace.event(
                        "direct_pipe_queue",
                        value["revision"].as_u64(),
                        Some(queue_time),
                        None,
                    );
                    if trace.enabled()
                        && let Some(confirmed) = value["confirmed_qpc"].as_i64()
                        && confirmed > 0
                    {
                        let dispatched = crate::latency_layers::qpc()?;
                        let duration = (dispatched - confirmed) as f64
                            / crate::latency_layers::qpc_frequency()?;
                        if let Some((start, end)) =
                            query_layout_ticks(&value, confirmed, dispatched)
                        {
                            let revision = value["revision"].as_u64();
                            if let Some(ticks) = query_editor_ticks(&value, confirmed) {
                                if let Some([decoded, drained]) = query_read_ticks(&value, ticks[1])
                                {
                                    trace.point("editor_first_decoded", revision, None, decoded);
                                    trace.point("editor_read_drained", revision, None, drained);
                                }
                                for (stage, qpc) in [
                                    "editor_loop_enter",
                                    "editor_begin_complete",
                                    "editor_key_received",
                                    "editor_native_dispatch",
                                    "editor_native_complete",
                                ]
                                .into_iter()
                                .zip(ticks)
                                {
                                    trace.point(stage, revision, None, qpc);
                                }
                            }
                            if let Some(count) = value["gen0_collections"].as_u64()
                                && count <= i32::MAX as u64
                            {
                                trace.event(
                                    "editor_gen0_collections",
                                    revision,
                                    None,
                                    Some(count as usize),
                                );
                            }
                            if let Some(first) = value["first_key_qpc"].as_i64()
                                && first > 0
                                && first <= confirmed
                            {
                                trace.point("editor_group_first_key", revision, None, first);
                            }
                            trace.point("direct_layout_start", revision, None, start);
                            trace.point("direct_layout_end", revision, None, end);
                            trace.point("direct_query_dispatch", revision, None, dispatched);
                        }
                        if duration >= 0.0 {
                            trace.event(
                                "direct_confirmed_to_dispatch",
                                value["revision"].as_u64(),
                                Some(Duration::from_secs_f64(duration)),
                                None,
                            );
                        }
                    }
                    match value["event"].as_str() {
                        Some("presented") if ready => {
                            if trace.enabled()
                                && let Some(frame) = value["frame_id"].as_u64()
                            {
                                trace.frame_event(
                                    "direct_presented_queue",
                                    value["revision"].as_u64(),
                                    Some(frame),
                                    Some(queue_time),
                                    Some(session.frame.saturating_sub(frame) as usize),
                                );
                            }
                            session.presented(&value);
                        }
                        Some("trace_point") if ready && trace.enabled() => {
                            let Some(stage) = diagnostic_stage(&value) else {
                                continue;
                            };
                            trace.point(
                                stage,
                                value["revision"].as_u64(),
                                value["frame_id"].as_u64(),
                                value["qpc"].as_i64().context("missing QPC timestamp")?,
                            );
                        }
                        Some("trace") if ready && trace.enabled() => {
                            let Some(stage) = diagnostic_stage(&value) else {
                                continue;
                            };
                            trace.frame_event(
                                stage,
                                value["revision"].as_u64(),
                                value["frame_id"].as_u64(),
                                value["duration_us"].as_u64().map(Duration::from_micros),
                                value["count"].as_u64().map(|count| count as usize),
                            );
                            if stage == "direct_readline_begin" {
                                trace.flush();
                            }
                        }
                        Some("trace_point" | "trace") if ready => {}
                        Some("hello") => {
                            ensure!(
                                !ready
                                    && value["protocol"] == 1
                                    && value["transport"] == "pipe"
                                    && value["host_mode"] == "direct",
                                "invalid capability negotiation"
                            );
                            ready = true;
                            if trace.enabled() {
                                trace.point(
                                    "direct_hello",
                                    None,
                                    None,
                                    crate::latency_layers::qpc()?,
                                );
                            }
                            let mut reader = pipe.receiver()?;
                            let received_tx = tx.clone();
                            thread::spawn(move || {
                                while let Ok((value, arrived)) = reader.read_json() {
                                    if received_tx
                                        .send(HostEvent::DirectMessage(value, arrived))
                                        .is_err()
                                    {
                                        return;
                                    }
                                }
                                let _ = received_tx.send(HostEvent::Eof);
                            });
                            let capabilities = value["capabilities"]
                                .as_array()
                                .context("missing direct capabilities")?;
                            ensure!(
                                [
                                    "revision",
                                    "frame_identity",
                                    "accept_identity",
                                    "utf16_edit"
                                ]
                                .iter()
                                .all(|name| capabilities.iter().any(|item| item == name)),
                                "incompatible direct capabilities"
                            );
                            pipe.write_json(&json!({"kind":"hello","token":token,"protocol":1,"host_mode":"direct","transport":"pipe","capabilities":capabilities,"up_arrow_history":settings.completion.up_arrow_history}))?;
                            automatic = value["automatic_menu"] == true;
                            adapter_status = json!({"shell_version":value["shell_version"],"psreadline_version":value["psreadline"],
                            "editor_mode":value["editor_mode"],"editor_patch":value["editor_patch"],"editor_dll_sha256":value["editor_dll_sha256"],"editor_fallback_reason":value["editor_fallback_reason"],
                            "terminal_restore":value["terminal_restore"], "terminal_connected":value["terminal_connected"], "terminal_fallback_reason":value["terminal_fallback_reason"],
                            "session_commands":{"source":"editor","count":0,"complete":false,"error":null},
                            "system_commands":{"source":"system module export metadata","count":0,"complete":false,"error":null},
                            "transport":"pipe","host_mode":"direct","automatic_menu":automatic && settings.completion.auto_trigger,
                            "disabled_reason":if automatic && !settings.completion.auto_trigger {json!("completion.auto_trigger is disabled")} else {value["disabled_reason"].clone()}});
                            if value["editor_mode"] != "editor_hooks_v1" {
                                adapter_status["session_commands"]["error"] = json!(
                                    "Session command enumeration requires the private editor extension"
                                );
                            }
                            status_writer.update(adapter_status.clone());
                            let system_tx = tx.clone();
                            let launch_started = Instant::now();
                            match crate::system_commands::start(&options.shell, move |result| {
                                let _ = system_tx.send(HostEvent::SystemCommands(1, result));
                            }) {
                                Ok(discovery) => system_discovery = Some(discovery),
                                Err(error) => {
                                    adapter_status["system_commands"] =
                                        system_discovery_failure(error);
                                    status_writer.update(adapter_status.clone());
                                }
                            }
                            trace.event(
                                "direct_system_discovery_launch",
                                None,
                                Some(launch_started.elapsed()),
                                None,
                            );
                        }
                        Some("terminal_fallback") if ready => {
                            adapter_status["terminal_connected"] = json!(false);
                            adapter_status["terminal_restore"] = json!("reserved_below_input");
                            adapter_status["terminal_fallback_reason"] =
                                value["terminal_fallback_reason"].clone();
                            status_writer.update(adapter_status.clone());
                            session.visible.clear();
                        }
                        Some("applied") if ready => {
                            if let Some((revision, frame, id, project)) = pending_learning.take()
                                && value["revision"].as_u64() == Some(revision)
                                && value["frame_id"].as_u64() == Some(frame)
                                && let Some(learning) = &learning
                            {
                                learning.accepted(&id, &project);
                            }
                        }
                        Some("accepted") if ready => {
                            last_run = match (
                                value["line"].as_str(),
                                value["cwd"].as_str(),
                                value["success"].as_bool(),
                            ) {
                                (Some(line), Some(cwd), Some(success))
                                    if settings.quick_fix.observe
                                        && !settings.history.is_private() =>
                                {
                                    crate::fix::LastRun::capture(line, Path::new(cwd), success)
                                }
                                _ => None,
                            };
                            if let (Some(journal), Some(line), Some(cwd)) =
                                (&journal, value["line"].as_str(), value["cwd"].as_str())
                            {
                                journal.accepted(line, Path::new(cwd), value["success"].as_bool());
                            }
                        }
                        Some("begin" | "end") if ready => {
                            let revision = value["revision"]
                                .as_u64()
                                .context("missing lifecycle revision")?;
                            ensure!(revision > session.revision, "stale lifecycle revision");
                            session.revision = revision;
                            session.visible.clear();
                            session.last_completion = None;
                            session.selected_id = None;
                            session.selection.reset();
                            session.accepting = false;
                            session.ui = None;
                            active_query = None;
                            command_session = (value["event"] == "begin").then_some(revision);
                            command_offset = 0;
                            command_snapshot_id = None;
                            pending_learning = None;
                            if value["event"] == "begin" {
                                if let Some(learning) = &learning {
                                    learning.refresh();
                                }
                                if !history_requested && settings.history.use_native() {
                                    history_requested = true;
                                    if let Some(path) = value["history_path"]
                                        .as_str()
                                        .filter(|path| !path.is_empty())
                                    {
                                        session.history_pending = true;
                                        let path = PathBuf::from(path);
                                        let history_tx = tx.clone();
                                        let limit = settings.workbench.history_limit;
                                        thread::spawn(move || {
                                            let started = Instant::now();
                                            let (values, partial, names) =
                                                crate::hub::history_snapshot(
                                                    limit,
                                                    &[],
                                                    Some(&path),
                                                );
                                            let _ = history_tx.send(HostEvent::HistoryLoaded(
                                                0,
                                                values,
                                                names,
                                                partial,
                                                started.elapsed(),
                                            ));
                                        });
                                    }
                                }
                                adapter_status["terminal_connected"] =
                                    value["terminal_connected"].clone();
                                adapter_status["terminal_fallback_reason"] =
                                    value["terminal_fallback_reason"].clone();
                                automatic = value["automatic_menu"] == true;
                                adapter_status["automatic_menu"] =
                                    json!(automatic && settings.completion.auto_trigger);
                                adapter_status["disabled_reason"] =
                                    if automatic && !settings.completion.auto_trigger {
                                        json!("completion.auto_trigger is disabled")
                                    } else {
                                        value["disabled_reason"].clone()
                                    };
                                status_writer.update(adapter_status.clone());
                                if let Some(cwd) = value["cwd"].as_str() {
                                    session.cwd = cwd.into();
                                    crate::packs::set_cwd(session.cwd.clone());
                                }
                                if let Ok(snapshot) =
                                    serde_json::from_value::<BTreeMap<String, String>>(
                                        value["environment"].clone(),
                                    )
                                {
                                    if trace.enabled() {
                                        if let Some(qpc) = value["snapshot_qpc"].as_i64() {
                                            trace.point(
                                                "child_environment_published",
                                                Some(revision),
                                                None,
                                                qpc,
                                            );
                                        }
                                        trace.point(
                                            "direct_environment_received",
                                            Some(revision),
                                            None,
                                            crate::latency_layers::qpc()?,
                                        );
                                        // Compare exact effective inputs without logging PATH or its entries.
                                        let differs = |name: &str, fallback: &str| {
                                            let parent = std::env::var(name)
                                                .unwrap_or_else(|_| fallback.to_owned());
                                            snapshot.get(name).map_or(fallback, String::as_str)
                                                != parent
                                        };
                                        trace.event(
                                            "index_environment_difference",
                                            Some(revision),
                                            None,
                                            Some(
                                                usize::from(differs("PATH", ""))
                                                    | (usize::from(differs(
                                                        "PATHEXT",
                                                        ".COM;.EXE;.BAT;.CMD",
                                                    )) << 1),
                                            ),
                                        );
                                    }
                                    worker.update(|w| {
                                        w.environment = Some((
                                            snapshot.get("PATH").cloned().unwrap_or_default(),
                                            snapshot
                                                .get("PATHEXT")
                                                .cloned()
                                                .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into()),
                                        ));
                                        w.started = true;
                                    });
                                    environment = Arc::new(snapshot);
                                }
                            } else if let Some(line) = value["line"].as_str().filter(|line| {
                                !settings.history.is_private() && blueberry_history::eligible(line)
                            }) {
                                history.retain(|previous| previous != line);
                                history.insert(0, line.to_owned());
                                history.truncate(settings.workbench.history_limit);
                            }
                            worker.update(|w| {
                                w.cancel = true;
                                w.query = None;
                            });
                        }
                        Some("commands_refresh")
                            if ready
                                && command_session.is_some()
                                && command_session == value["session"].as_u64() =>
                        {
                            command_offset = 0;
                            command_snapshot_id = None;
                            system_generation += 1;
                            adapter_status["system_commands"] = json!({"source":"system module export metadata","count":0,"complete":false,"error":null});
                            status_writer.update(adapter_status.clone());
                            let generation = system_generation;
                            let system_tx = tx.clone();
                            system_discovery.take();
                            match crate::system_commands::start_cached(
                                &options.shell,
                                true,
                                move |result| {
                                    let _ = system_tx
                                        .send(HostEvent::SystemCommands(generation, result));
                                },
                            ) {
                                Ok(discovery) => system_discovery = Some(discovery),
                                Err(error) => {
                                    adapter_status["system_commands"] =
                                        system_discovery_failure(error);
                                    status_writer.update(adapter_status.clone());
                                }
                            }
                            worker.update(|w| w.refresh = true);
                        }
                        Some("commands_started")
                            if ready
                                && command_session.is_some()
                                && command_session == value["session"].as_u64() =>
                        {
                            command_snapshot_id = value["snapshot"].as_str().map(str::to_owned);
                            command_offset = 0;
                            command_complete = false;
                        }
                        Some("commands") if ready => {
                            if !command_batch_matches(
                                &value,
                                command_session,
                                command_snapshot_id.as_deref(),
                                command_offset,
                                command_complete,
                            ) {
                                continue;
                            }
                            if let Some((commands, complete)) = command_snapshot.receive(&value) {
                                command_complete = complete;
                                command_offset +=
                                    value["commands"].as_array().map_or(0, |v| v.len()) as u64;
                                adapter_status["session_commands"] = json!({"source":"editor","count":commands.len(),"complete":complete,"session":command_session,"error":null});
                                status_writer.update(adapter_status.clone());
                                worker.update(|w| w.commands = Some(commands));
                            }
                        }
                        Some("commands_error")
                            if ready
                                && command_session.is_some()
                                && command_session == value["session"].as_u64() =>
                        {
                            adapter_status["session_commands"]["error"] = value["error"].clone();
                            status_writer.update(adapter_status.clone());
                        }
                        Some("hub" | "query" | "cancel")
                            if ready
                                && (automatic
                                    || value["manual"] == true
                                    || value["event"] == "cancel") =>
                        {
                            session.query(&value)?;
                            let cwd =
                                PathBuf::from(value["cwd"].as_str().context("missing shell cwd")?);
                            // Begin already published the prompt directory. Ordinary edits
                            // must not wake the project scanner or re-arm filesystem watches.
                            if session.cwd != cwd {
                                session.cwd = cwd.clone();
                                crate::packs::set_cwd(cwd.clone());
                            }
                            let trigger = crate::trigger::policy(
                                &settings,
                                &session.line,
                                session.cursor,
                                value["manual"] == true,
                            );
                            if value["event"] == "cancel"
                                || (value["event"] == "query"
                                    && (!trigger.show || session.line.trim().is_empty()))
                            {
                                session.ui = None;
                                active_query = None;
                                worker.update(|w| {
                                    w.cancel = true;
                                    w.query = None;
                                });
                                // Skip the reply only for an empty automatic edit
                                // already cleared by the editor. Other clients and
                                // explicit cancellation still need their clear frame.
                                if value["cleared"] == true
                                    && value["event"] == "query"
                                    && session.line.is_empty()
                                    && !session.manual
                                    && !session.searching
                                    && value["resources"] != true
                                {
                                    trace.event(
                                        "direct_editor_cleared",
                                        Some(session.revision),
                                        None,
                                        None,
                                    );
                                } else {
                                    pipe.write_json(&session.clear_frame(&token))?;
                                }
                                continue;
                            }
                            if value["event"] == "hub" {
                                trace.event(
                                    "direct_hub_opened",
                                    Some(session.revision),
                                    None,
                                    None,
                                );
                                trace.flush();
                                worker.update(|w| {
                                    w.cancel = true;
                                    w.query = None;
                                });
                                let mut workbench = Workbench::default();
                                workbench.open();
                                workbench.catalog =
                                    worker.0.0.lock().unwrap().catalog_snapshot.clone();
                                workbench.ranking = crate::hub::intent::Context::new(
                                    &session.cwd,
                                    learning.as_ref().map(Learning::snapshot),
                                );
                                if settings.quick_fix.observe && !settings.history.is_private() {
                                    workbench.last_failed = last_run
                                        .as_ref()
                                        .and_then(|r| r.failed_at(&session.cwd))
                                        .map(str::to_owned);
                                }
                                workbench.generation = session.revision;
                                session.ui = Some(workbench);
                                pipe.write_json(&session.refresh_hub(&settings, &token, &history))?;
                                continue;
                            }
                            session.ui = None;
                            let tool = session.line.split_whitespace().next().unwrap_or("");
                            if settings.resources_for(tool) == "automatic"
                                || (value["resources"] == true
                                    && settings.resources.remote_on_demand
                                    && settings.resources_for(tool) != "off")
                            {
                                Arc::make_mut(&mut environment)
                                    .insert("BLUEBERRY_REMOTE_REQUESTED".into(), "1".into());
                            }
                            let query = Query {
                                revision: session.revision,
                                line: session.line.clone(),
                                cursor: session.cursor,
                                cwd,
                                limit: settings.completion.max_results,
                                descriptions: descriptions.clone(),
                                context: None,
                                fuzzy: settings.completion.fuzzy,
                                usage: learning.as_ref().map(Learning::snapshot),
                                environment: environment.clone(),
                                environment_history: if crate::trigger::history(&settings, tool) {
                                    environment_history.clone()
                                } else {
                                    Arc::default()
                                },
                                dynamic: settings.dynamic_for(tool),
                                searching: session.searching,
                                help_enabled: settings.help_for(tool),
                                delay: trigger.delay,
                                queued_at: arrived,
                            };
                            active_query = Some(query.clone());
                            if environment.contains_key("BLUEBERRY_REMOTE_REQUESTED") {
                                Arc::make_mut(&mut environment)
                                    .remove("BLUEBERRY_REMOTE_REQUESTED");
                            }
                            worker.update(|w| w.query = Some(query));
                        }
                        Some("accept") if ready => {
                            if let Some(mut edit) = session.accept(&value, &token) {
                                if learning.is_some()
                                    && let (Some(frame), Some(id)) =
                                        (value["frame_id"].as_u64(), value["candidate_id"].as_str())
                                    && !id.starts_with("suggestion:")
                                {
                                    pending_learning = Some((
                                        session.revision,
                                        frame,
                                        id.to_owned(),
                                        session.cwd.clone(),
                                    ));
                                    edit["ack"] = json!("applied");
                                }
                                session.accepting = true;
                                worker.update(|w| {
                                    w.cancel = true;
                                    w.query = None;
                                });
                                pipe.write_json(&edit)?;
                            }
                        }
                        Some("ui_key") if ready => {
                            trace.event("direct_ui_key", value["revision"].as_u64(), None, None);
                            trace.flush();
                            // An explicit palette/filter owns its visible snapshot until the next native edit.
                            active_query = None;
                            let frame = match session.ui_key(
                                &value,
                                &settings,
                                &token,
                                &history,
                                (&environment, &command_snapshot.previous),
                            ) {
                                Ok(frame) => frame,
                                Err(error) => {
                                    if let Some(ui) = session.ui.as_mut() {
                                        if let Some(form) = ui.form.as_mut()
                                            && form.current().is_none()
                                        {
                                            form.back();
                                        }
                                        ui.error = Some(format!("{error:#}"));
                                        ui.generation = session.revision;
                                        session.refresh_hub(&settings, &token, &history)
                                    } else {
                                        session.clear_frame(&token)
                                    }
                                }
                            };
                            pipe.write_json(&frame)?;
                            session.request_values(tx.clone(), environment.clone());
                        }
                        Some("menu_key") if ready => {
                            match session.navigate(&value, &settings, &token) {
                                Ok(frame) => pipe.write_json(&frame)?,
                                Err(_) => {
                                    // A displayed frame may have aged out. Dismiss it,
                                    // but never tear down the service for a stale key.
                                    if let Some(frame) = session.layout(&value, &settings, &token) {
                                        pipe.write_json(&frame)?;
                                    }
                                    trace.event(
                                        "direct_stale_navigation",
                                        value["revision"].as_u64(),
                                        None,
                                        None,
                                    );
                                }
                            }
                        }
                        Some("layout") if ready => {
                            if let Some(frame) = session.layout(&value, &settings, &token) {
                                pipe.write_json(&frame)?;
                            }
                        }
                        _ => bail!("unexpected direct protocol event"),
                    }
                }
                // A sidecar failure leaves the inherited shell and its original
                // editing actions running. Do not restart or kill the user's shell.
                Some(HostEvent::Eof) => {
                    adapter_status["automatic_menu"] = json!(false);
                    adapter_status["disabled_reason"] = json!("session pipe disconnected");
                    status_writer.update(adapter_status.clone());
                    return Ok(match child.as_mut() {
                        Some(editor) => report_editor_exit(editor.wait()?, &trace),
                        None => 0,
                    });
                }
                other => completion_event = other,
            }
            if let Some(event) = completion_event {
                if let HostEvent::Completion(revision, _, _) = &event
                    && ready
                    && session.ui.is_none()
                    && session.filter.is_none()
                    && !session.accepting
                    && active_query.as_ref().is_some_and(|query| {
                        query.revision == *revision
                            && query.line == session.line
                            && query.cursor == session.cursor
                    })
                {
                    if !deferred
                        && !session.manual
                        && !session.searching
                        && RefreshQueue::congested(&session)
                    {
                        refreshes.defer(&session, event);
                        continue;
                    }
                    // Move only after the guarded completion arm is selected;
                    // the other event variants remain available to their arms.
                    let HostEvent::Completion(revision, mut completion, queued) = event else {
                        unreachable!("completion event confirmed above")
                    };
                    let rendered = Instant::now();
                    let allocated = crate::allocation_diagnostics::snapshot();
                    if session.ui.is_none()
                        && !session.searching
                        && session.cursor == session.line.len()
                        && !session.line.contains(['\n', '\r'])
                    {
                        crate::hub::extend_suggestions(
                            &mut completion,
                            &settings,
                            &session.line,
                            &history,
                        );
                    }
                    // Check after local suggestions so even a single saved
                    // command is selectable immediately. A released frame
                    // has already exhausted its waiting budget.
                    if !deferred {
                        let Some(ready) =
                            refreshes.initial_frame(&session, revision, completion, queued)
                        else {
                            continue;
                        };
                        completion = ready;
                    }
                    // Equality includes replacement ranges, insertion policy,
                    // errors and pending state, not just visible row labels.
                    if !session.manual
                        && !session.searching
                        && session.last_completion.as_deref() == Some(&completion)
                    {
                        continue;
                    }
                    let frame = session.render(completion, &settings, &token);
                    let render_elapsed = rendered.elapsed();
                    trace.allocations("direct_menu_allocations", Some(session.revision), allocated);
                    trace.event(
                        "direct_menu_render",
                        Some(session.revision),
                        Some(render_elapsed),
                        frame["lines"].as_array().map(Vec::len),
                    );
                    let output = Instant::now();
                    if trace.enabled() {
                        trace.point(
                            "direct_frame_ready",
                            Some(session.revision),
                            frame["frame_id"].as_u64(),
                            crate::latency_layers::qpc()?,
                        );
                    }
                    let allocated = crate::allocation_diagnostics::snapshot();
                    pipe.write_json(&frame)?;
                    trace.allocations(
                        "direct_frame_allocations",
                        Some(session.revision),
                        allocated,
                    );
                    if trace.enabled() {
                        trace.point(
                            "direct_frame_sent",
                            Some(session.revision),
                            frame["frame_id"].as_u64(),
                            crate::latency_layers::qpc()?,
                        );
                    }
                    trace.event(
                        "direct_frame_written",
                        Some(session.revision),
                        Some(output.elapsed()),
                        frame["lines"].as_array().map(Vec::len),
                    );
                } else if let HostEvent::SystemCommands(generation, result) = event {
                    if generation == system_generation {
                        match result {
                            Ok(commands) => {
                                adapter_status["system_commands"] = json!({"source":"system module export metadata","count":commands.len(),"complete":true,"error":null});
                                worker.update(|w| w.system_commands = Some(commands));
                            }
                            Err(error) => {
                                adapter_status["system_commands"] = system_discovery_failure(error);
                            }
                        }
                        adapter_status["system_commands"]["cache"] =
                            json!(system_discovery.as_ref().map(|d| d.cache_status()));
                        status_writer.update(adapter_status.clone());
                    }
                } else if let HostEvent::HistoryLoaded(_, values, names, partial, elapsed) = event {
                    if let Some(learning) = &learning
                        && settings.history.use_native()
                    {
                        learning.set_history(crate::native_history::counts(
                            values.iter().map(String::as_str),
                        ));
                    }
                    environment_history = names.into();
                    trace.event("history_load", None, Some(elapsed), Some(values.len()));
                    let mut merged = history.clone();
                    merged.extend(values);
                    let mut seen = std::collections::HashSet::new();
                    history = merged
                        .into_iter()
                        .filter(|line| seen.insert(line.clone()))
                        .take(settings.workbench.history_limit)
                        .collect();
                    session.history_pending = false;
                    session.history_partial = partial;
                    if session.ui.is_some() {
                        pipe.write_json(&session.refresh_hub(&settings, &token, &history))?;
                    }
                } else if let HostEvent::FormValues(
                    generation,
                    name,
                    values,
                    _,
                    cwd,
                    captured_environment,
                ) = event
                {
                    if let Some(ui) = session.ui.as_mut()
                        && cwd == session.cwd
                        && captured_environment == environment
                        && ui.generation == generation
                        && let Some(form) = ui.form.as_mut()
                        && form.current().is_some_and(|field| field.name == name)
                    {
                        ui.loading_values = false;
                        match values {
                            Ok(values) => form.set_values(&name, values),
                            Err(error) => ui.error = Some(error),
                        }
                        pipe.write_json(&session.refresh_hub(&settings, &token, &history))?;
                    }
                } else if matches!(event, HostEvent::CommandsChanged) && session.ui.is_some() {
                    pipe.write_json(&session.refresh_hub(&settings, &token, &history))?;
                }
            }
        }
    })();
    let code = match served {
        Ok(code) => code,
        Err(error) => {
            adapter_status["automatic_menu"] = json!(false);
            adapter_status["disabled_reason"] =
                json!(format!("direct service disabled: {error:#}"));
            status_writer.update(adapter_status.clone());
            pipe.disable();
            drop(worker);
            trace.event("direct_service_disabled", None, None, None);
            trace.flush();
            match child.as_mut() {
                Some(editor) => report_editor_exit(editor.wait()?, &trace),
                None => 0,
            }
        }
    };
    // The pipe can close before the process handle signals. Prefer the
    // observed shell exit over a secondary disconnect. Never replay input.
    if code == crate::status::CLR_EXCEPTION_EXIT {
        let reason = crate::status::clr_exit_notice(settings.ui.language.english());
        eprintln!("Blueberry: {reason}");
        adapter_status["automatic_menu"] = json!(false);
        adapter_status["editor_exit_code"] = json!(code);
        adapter_status["disabled_reason"] = json!(reason);
        status_writer.finish(adapter_status);
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_clock_batch_is_optional_and_bound_to_the_query() {
        let read = |ticks: Value| {
            query_editor_ticks(
                &json!({"event":"query", "first_key_qpc":4, "editor_qpc":ticks}),
                9,
            )
        };
        assert_eq!(read(json!([1, 2, 5, 6, 7])), Some([1, 2, 5, 6, 7]));
        assert_eq!(read(json!([2, 4, 4, 9, 9])), Some([2, 4, 4, 9, 9]));
        for invalid in [
            Value::Null,
            json!([]),
            json!([1, 2, 5, 6]),
            json!([1, 2, 5, 6, 7, 8]),
            json!([1, 2, "5", 6, 7]),
            json!([0, 2, 5, 6, 7]),
            json!([3, 2, 5, 6, 7]),
            json!([1, 5, 5, 6, 7]),
            json!([1, 2, 3, 6, 7]),
            json!([1, 2, 6, 5, 7]),
            json!([1, 2, 5, 7, 6]),
            json!([1, 2, 5, 6, 10]),
        ] {
            assert_eq!(read(invalid), None);
        }
        let stale = json!({"event":"cancel", "first_key_qpc":4, "editor_qpc":[1, 2, 5, 6, 7]});
        assert_eq!(query_editor_ticks(&stale, 9), None);
        let old = json!({"event":"query", "first_key_qpc":4});
        assert_eq!(query_editor_ticks(&old, 9), None);
    }

    #[test]
    fn reader_clocks_must_precede_the_first_dispatch_and_follow_begin() {
        let read =
            |clocks: Value| query_read_ticks(&json!({"first_key_qpc":6, "read_qpc":clocks}), 2);
        assert_eq!(read(json!([2, 6])), Some([2, 6]));
        assert_eq!(read(json!([5, 5])), Some([5, 5]));
        for invalid in [
            Value::Null,
            json!([]),
            json!([4]),
            json!([3, 4, 5]),
            json!(["4", 5]),
            json!([1, 3]),
            json!([4, 3]),
            json!([4, 7]),
        ] {
            assert_eq!(read(invalid), None);
        }
        assert_eq!(query_read_ticks(&json!({"first_key_qpc":6}), 2), None);
    }

    #[test]
    fn query_layout_diagnostics_require_an_ordered_pair_within_the_request() {
        let read = |v: serde_json::Value| query_layout_ticks(&v, 10, 20);
        assert_eq!(read(json!({"confirmed_qpc": 10})), None);
        assert_eq!(read(json!({"layout_start_qpc": 15})), None);
        assert_eq!(
            read(json!({"layout_start_qpc": "15", "layout_end_qpc": 16})),
            None
        );
        for (start, end, expected) in [
            (10, 20, Some((10, 20))),
            (13, 13, Some((13, 13))),
            (9, 16, None),
            (15, 14, None),
            (15, 21, None),
        ] {
            assert_eq!(
                read(json!({"layout_start_qpc": start, "layout_end_qpc": end})),
                expected
            );
        }
    }

    #[test]
    fn metadata_launch_errors_are_terminal() {
        let status = system_discovery_failure(anyhow::anyhow!("worker unavailable"));
        assert_eq!(status["complete"], true);
        assert_eq!(status["count"], 0);
        assert_eq!(status["error"], "worker unavailable");
    }

    #[test]
    fn slow_editor_retains_only_the_latest_automatic_refresh() {
        let (tx, rx) = mpsc::sync_channel(2);
        let mut queue = RefreshQueue::default();
        let mut session = Session::new();
        let query = |revision| json!({"revision":revision,"line":"x","cursor":1});
        session.query(&query(1)).unwrap();
        let rows = Completion {
            candidates: vec![Candidate {
                label: "x".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let paint = |s: &mut Session| s.render(rows.clone(), &Config::default(), "token");
        let update = |n| {
            HostEvent::Completion(
                1,
                Completion {
                    argument_hint: format!("revision {n}"),
                    ..Default::default()
                },
                Instant::now(),
            )
        };
        let first = paint(&mut session);
        assert!(!RefreshQueue::congested(&session));
        paint(&mut session);
        assert!(RefreshQueue::congested(&session));
        queue.defer(&session, update(1));
        let deadline = queue.pending.as_ref().unwrap().deadline;
        queue.defer(&session, update(2));
        assert_eq!(queue.pending.as_ref().unwrap().deadline, deadline);
        // A control message goes straight through. Simulate the editor's
        // acknowledgement without relying on wall-clock scheduling.
        queue.pending.as_mut().unwrap().deadline = Instant::now() + Duration::from_secs(60);
        tx.send(HostEvent::DirectMessage(first, Instant::now()))
            .unwrap();
        let (Some(HostEvent::DirectMessage(frame, _)), false) = queue.receive(&session, &rx) else {
            panic!("lost acknowledgement");
        };
        session.presented(&frame);
        assert!(!RefreshQueue::congested(&session));
        assert!(matches!(queue.receive(&session, &rx),
            (Some(HostEvent::Completion(1, result, _)), true) if result.argument_hint == "revision 2"));

        paint(&mut session);
        assert!(RefreshQueue::congested(&session));
        queue.defer(&session, update(3));
        queue.pending.as_mut().unwrap().deadline = Instant::now();
        assert!(matches!(queue.receive(&session, &rx),
            (Some(HostEvent::Completion(1, result, _)), true) if result.argument_hint == "revision 3"));

        queue.defer(&session, update(4));
        session.query(&query(2)).unwrap();
        tx.send(HostEvent::Eof).unwrap();
        assert!(matches!(
            queue.receive(&session, &rx),
            (Some(HostEvent::Eof), false)
        ));
        assert!(queue.pending.is_none());
        assert!(!RefreshQueue::congested(&session));
    }

    #[test]
    fn fast_provider_supersedes_loading_without_holding_controls_or_candidates() {
        let (tx, rx) = mpsc::sync_channel(2);
        let mut queue = RefreshQueue::default();
        let mut session = Session::new();
        session
            .query(&json!({"revision":1,"line":"cd a","cursor":4}))
            .unwrap();
        let loading = Completion {
            pending: true,
            incomplete: true,
            ..Default::default()
        };
        let now = Instant::now();
        assert!(
            queue
                .initial_frame(&session, 1, loading.clone(), now)
                .is_none()
        );
        assert_eq!(
            queue.pending.as_ref().unwrap().deadline,
            now + Duration::from_millis(2)
        );
        // Keep the test independent of scheduler latency.
        queue.pending.as_mut().unwrap().deadline = now + Duration::from_secs(60);
        tx.send(HostEvent::CommandsChanged).unwrap();
        let selectable = Completion {
            candidates: vec![Candidate {
                label: "abc".into(),
                ..Default::default()
            }],
            ..loading
        };
        tx.send(HostEvent::Completion(1, selectable.clone(), now))
            .unwrap();
        assert!(matches!(
            queue.receive(&session, &rx),
            (Some(HostEvent::CommandsChanged), false)
        ));
        let (Some(HostEvent::Completion(id, result, queued)), false) = queue.receive(&session, &rx)
        else {
            panic!("lost selectable result");
        };
        assert_eq!(
            queue.initial_frame(&session, id, result, queued),
            Some(selectable)
        );
        assert!(queue.pending.is_none());
    }

    #[test]
    fn loading_deadline_is_bounded_and_stale_status_is_discarded() {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut queue = RefreshQueue::default();
        let mut session = Session::new();
        let loading = Completion {
            pending: true,
            ..Default::default()
        };
        let now = Instant::now();
        let hold = |q: &mut RefreshQueue, s: &Session, time| {
            q.initial_frame(s, s.revision, loading.clone(), time)
                .is_none()
        };
        session.manual = true;
        assert!(!hold(&mut queue, &session, now));
        session.manual = false;
        session.searching = true;
        assert!(!hold(&mut queue, &session, now));
        session.searching = false;
        assert!(hold(&mut queue, &session, now));
        assert!(hold(&mut queue, &session, now + Duration::from_millis(1)));
        assert_eq!(
            queue.pending.as_ref().unwrap().deadline,
            now + Duration::from_millis(2)
        );
        queue.pending.as_mut().unwrap().deadline = Instant::now();
        assert!(matches!(queue.receive(&session, &rx),
            (Some(HostEvent::Completion(_, result, _)), true) if result == loading));
        for immediate in [
            Completion::default(),
            Completion {
                error: Some("unavailable".into()),
                ..loading.clone()
            },
        ] {
            assert!(hold(&mut queue, &session, now));
            assert_eq!(
                queue.initial_frame(&session, 0, immediate.clone(), now),
                Some(immediate)
            );
            assert!(queue.pending.is_none());
        }
        assert!(hold(&mut queue, &session, now));
        session
            .query(&json!({"revision":1,"line":"b","cursor":1}))
            .unwrap();
        tx.send(HostEvent::Eof).unwrap();
        assert!(matches!(
            queue.receive(&session, &rx),
            (Some(HostEvent::Eof), false)
        ));
        assert!(queue.pending.is_none());
        session.last_completion = Some(Arc::new(Completion::default()));
        assert!(!hold(&mut queue, &session, now));
    }

    #[test]
    fn queued_arrows_use_the_displayed_order_and_keep_menu_boundaries() {
        use config::Boundary::{Exit, Wait, Wrap};
        for (boundary, key, expected) in [
            (Wrap, "DownArrow", "b"),
            (Wrap, "UpArrow", "c"),
            (Wait, "DownArrow", "c"),
            (Wait, "UpArrow", "a"),
            (Exit, "DownArrow", ""),
        ] {
            let mut settings = Config::default();
            settings.completion.boundary = boundary;
            let mut session = Session::new();
            session
                .query(&json!({"revision":1,"line":"x","cursor":1}))
                .unwrap();
            let mut rows = Completion {
                replace_end: 1,
                candidates: ["a", "b", "c"]
                    .into_iter()
                    .map(|id| Candidate {
                        id: id.into(),
                        label: id.into(),
                        insert_text: id.into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            let frame = session.render(rows.clone(), &settings, "token");
            let mut request = json!({"revision":2,"line":"x","cursor":1,
                "frame_id":frame["frame_id"],"candidate_id":"a","key":key,
                "modifiers":0,"arrow_steps":4});
            if boundary == Exit {
                assert!(frame.get("arrow_limit").is_none());
                assert!(session.navigate(&request, &settings, "token").is_err());
                continue;
            }
            assert_eq!(frame["arrow_limit"], MAX_ARROW_STEPS);
            for (field, value) in [
                ("arrow_steps", json!(0)),
                ("arrow_steps", json!(MAX_ARROW_STEPS + 1)),
                ("arrow_steps", json!("4")),
                ("modifiers", json!(1)),
                ("key", json!("F1")),
                ("key", json!("PageDown")),
                ("candidate_id", json!("b")),
                ("cursor", json!(0)),
            ] {
                let mut invalid = request.clone();
                invalid[field] = value;
                assert!(session.navigate(&invalid, &settings, "token").is_err());
                assert_eq!(session.revision, 1);
            }
            rows.candidates.swap(1, 2);
            session.render(rows, &settings, "token");
            let moved = session.navigate(&request, &settings, "token").unwrap();
            assert_eq!(moved["candidate_id"], expected);
            assert!(session.navigate(&request, &settings, "token").is_err());
            request["frame_id"] = moved["frame_id"].clone();
            request["candidate_id"] = moved["candidate_id"].clone();
            assert_eq!(session.accept(&request, "token").unwrap()["text"], expected);
        }
    }

    #[test]
    fn automatic_selection_follows_late_best_candidate() {
        let mut session = Session::new();
        session
            .query(&json!({"revision":1,"line":"car","cursor":3}))
            .unwrap();
        let completion = |names: &[&str], incomplete| Completion {
            replace_end: 3,
            incomplete,
            candidates: names
                .iter()
                .map(|name| Candidate {
                    id: (*name).into(),
                    label: (*name).into(),
                    insert_text: (*name).into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let config = Config::default();
        let early = session.render(completion(&["gcc-ar"], true), &config, "token");
        session
            .navigate(
                &json!({"revision":2,"line":"car","cursor":3,
            "frame_id":early["frame_id"],"candidate_id":"gcc-ar","key":"F1"}),
                &config,
                "token",
            )
            .unwrap();
        session
            .layout(
                &json!({"revision":3,"line":"car","cursor":3,"width":40,"rows":12}),
                &config,
                "token",
            )
            .unwrap();
        let frame = session.render(completion(&["cargo", "gcc-ar"], false), &config, "token");
        assert_eq!(frame["candidate_id"], "cargo");
        let request = json!({"revision":3,"line":"car","cursor":3,
            "frame_id":frame["frame_id"],"candidate_id":"cargo"});
        session.render(completion(&["car-new"], false), &config, "token");
        assert_eq!(session.accept(&request, "token").unwrap()["text"], "cargo");
        session
            .query(&json!({"revision":4,"line":"new","cursor":3}))
            .unwrap();
        assert!(session.accept(&request, "token").is_none());
    }
    #[test]
    fn visible_frame_keeps_its_replacement_when_same_identity_is_refreshed() {
        let mut session = Session::new();
        session
            .query(&json!({"revision":1,"line":"git st","cursor":6}))
            .unwrap();
        let config = Config::default();
        let mut snapshot = Completion {
            replace_start: 4,
            replace_end: 6,
            candidates: vec![Candidate {
                id: "stable-id".into(),
                label: "stable-id".into(),
                insert_text: "status-before".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let old = session.render(snapshot.clone(), &config, "token");
        snapshot.candidates[0].insert_text = "status-after".into();
        let current = session.render(snapshot, &config, "token");
        for (frame, text) in [(old, "status-before"), (current, "status-after")] {
            let request = json!({"revision":1,"line":"git st","cursor":6,
                "frame_id":frame["frame_id"],"candidate_id":frame["candidate_id"]});
            let edit = session.accept(&request, "token").unwrap();
            assert_eq!(edit["text"], text);
            assert_eq!(edit["start"], 4);
            assert_eq!(edit["length"], 2);
        }
    }
    #[test]
    fn command_batches_reject_old_prompts_wrong_snapshots_gaps_and_completed_replays() {
        let value = json!({"session":10,"snapshot":"current","offset":64});
        assert!(command_batch_matches(
            &value,
            Some(10),
            Some("current"),
            64,
            false
        ));
        assert!(!command_batch_matches(
            &value,
            Some(11),
            Some("current"),
            64,
            false
        ));
        assert!(!command_batch_matches(
            &value,
            None,
            Some("current"),
            64,
            false
        ));
        assert!(!command_batch_matches(
            &value,
            Some(10),
            Some("next"),
            64,
            false
        ));
        assert!(!command_batch_matches(
            &value,
            Some(10),
            Some("current"),
            128,
            false
        ));
        assert!(!command_batch_matches(
            &value,
            Some(10),
            Some("current"),
            64,
            true
        ));
    }
    #[test]
    fn accept_requires_visible_identity_revision_and_utf16_buffer() {
        let mut session = Session::new();
        session
            .query(&json!({"revision":1,"line":"😀 gi right","cursor":5}))
            .unwrap();
        let completion = Completion {
            replace_start: 5,
            replace_end: 7,
            candidates: vec![Candidate {
                label: "git".into(),
                insert_text: "git".into(),
                id: "git-stable".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let frame = session.render(completion, &Config::default(), "token");
        let mut accept = json!({"revision":1,"frame_id":frame["frame_id"],"candidate_id":"git-stable","line":"😀 gi right","cursor":5});
        let edit = session.accept(&accept, "token").unwrap();
        assert_eq!(edit["start"], 3);
        assert_eq!(edit["length"], 2);
        accept["candidate_id"] = json!("other");
        assert!(session.accept(&accept, "token").is_none());
        accept["candidate_id"] = json!("git-stable");
        accept["cursor"] = json!(4);
        assert!(session.accept(&accept, "token").is_none());
        accept["cursor"] = json!(5);
        accept["revision"] = json!(0);
        assert!(session.accept(&accept, "token").is_none());
    }
    #[test]
    fn stale_queries_and_surrogate_middle_are_rejected() {
        let mut session = Session::new();
        assert!(
            session
                .query(&json!({"revision":1,"line":"😀","cursor":1}))
                .is_err()
        );
        session
            .query(&json!({"revision":1,"line":"😀","cursor":2}))
            .unwrap();
        assert!(
            session
                .query(&json!({"revision":1,"line":"wrong","cursor":0}))
                .is_err()
        );
        assert_eq!(session.line, "😀");
    }
    #[test]
    fn path_selection_survives_incomplete_refresh_and_layout_but_not_final_removal() {
        let config = Config::default();
        let mut session = Session::new();
        session
            .query(&json!({"revision":1,"line":"cat ./","cursor":6,"available_rows":12}))
            .unwrap();
        let completion = Completion {
            replace_start: 4,
            replace_end: 6,
            candidates: ["a", "b", "c"]
                .into_iter()
                .map(|name| Candidate {
                    id: name.into(),
                    label: name.into(),
                    insert_text: name.into(),
                    kind: crate::model::CandidateKind::File,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let first = session.render(completion.clone(), &config, "token");
        let second = session
            .navigate(
                &json!({"revision":2,"line":"cat ./","cursor":6,
            "frame_id":first["frame_id"],"candidate_id":"a","key":"DownArrow"}),
                &config,
                "token",
            )
            .unwrap();
        assert_eq!(second["candidate_id"], "b");
        let empty = Completion {
            candidates: vec![],
            incomplete: true,
            ..completion.clone()
        };
        assert_eq!(
            session.render(empty.clone(), &config, "token")["candidate_id"],
            "b"
        );
        let layout = session
            .layout(
                &json!({"revision":3,"line":"cat ./","cursor":6,
            "width":25,"rows":4,"available_rows":1}),
                &config,
                "token",
            )
            .unwrap();
        assert_eq!(layout["candidate_id"], "b");
        assert_eq!(layout["lines"].as_array().unwrap().len(), 1);
        assert!(layout["lines"][0].as_str().unwrap().contains('b'));
        let final_empty = session.render(
            Completion {
                incomplete: false,
                ..empty
            },
            &config,
            "token",
        );
        assert_eq!(final_empty["candidate_id"], "");
        assert_eq!(final_empty["lines"].as_array().unwrap().len(), 1);
        assert!(
            final_empty["lines"][0]
                .as_str()
                .unwrap()
                .contains("没有匹配")
        );
    }
    #[test]
    fn layout_rejects_old_or_changed_buffers() {
        let mut session = Session::new();
        session
            .query(&json!({"revision":5,"line":"cat ./","cursor":6}))
            .unwrap();
        for value in [
            json!({"revision":4,"line":"cat ./","cursor":6}),
            json!({"revision":6,"line":"cat x","cursor":5}),
            json!({"revision":6,"line":"cat ./","cursor":4}),
        ] {
            assert!(
                session
                    .layout(&value, &Config::default(), "token")
                    .is_none()
            );
        }
        assert_eq!(session.revision, 5);
    }
}

#[cfg(test)]
mod status_frame_tests {
    use super::*;
    #[test]
    fn acknowledged_frame_survives_discovery_burst_and_old_ack_is_ignored() {
        let mut session = Session::new();
        session
            .query(&json!({"revision":1,"line":"gi","cursor":2}))
            .unwrap();
        let config = Config::default();
        let completion = Completion {
            replace_end: 2,
            candidates: vec![Candidate {
                id: "git".into(),
                label: "git".into(),
                insert_text: "git".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let first = session.render(completion.clone(), &config, "test");
        let ack = json!({"revision":1,"frame_id":first["frame_id"],"candidate_id":"git"});
        // Acknowledgement itself can queue behind an initial scan burst.
        for _ in 0..64 {
            session.render(completion.clone(), &config, "test");
        }
        session.presented(&ack);
        for _ in 0..4100 {
            session.render(completion.clone(), &config, "test");
        }
        assert!(session.visible.len() <= 4096);
        let accept = json!({"revision":1,"frame_id":first["frame_id"],"candidate_id":"git","line":"gi","cursor":2});
        assert!(session.accept(&accept, "test").is_some());
        let newest = session.render(completion, &config, "test");
        session
            .presented(&json!({"revision":1,"frame_id":newest["frame_id"],"candidate_id":"git"}));
        session.presented(&ack);
        assert_eq!(session.presented_frame, newest["frame_id"].as_u64());
        assert_eq!(session.visible.len(), 1);
    }
    #[test]
    fn status_frames_have_no_edit_identity_and_manual_empty_is_visible() {
        let mut session = Session::new();
        session.line = "unknown".into();
        session.cursor = 7;
        session.revision = 1;
        let settings = Config::default();
        let loading = session.render(
            Completion {
                pending: true,
                incomplete: true,
                ..Default::default()
            },
            &settings,
            "test",
        );
        assert!(!loading["lines"].as_array().unwrap().is_empty());
        assert_eq!(loading["candidate_id"], "");
        assert!(session.visible.is_empty());
        let accept = json!({"revision":1,"frame_id":loading["frame_id"],"candidate_id":"","line":"unknown","cursor":7});
        assert!(session.accept(&accept, "test").is_none());
        let empty = session.render(Completion::default(), &settings, "test");
        assert_eq!(empty["lines"].as_array().unwrap().len(), 1);
        assert_eq!(empty["candidate_id"], "");
        session.line.clear();
        session.cursor = 0;
        let blank = session.render(Completion::default(), &settings, "test");
        assert!(blank["lines"].as_array().unwrap().is_empty());
        session.manual = true;
        let empty = session.render(Completion::default(), &settings, "test");
        assert_eq!(empty["lines"].as_array().unwrap().len(), 1);
        assert!(session.visible.is_empty());
        let old: Completion = serde_json::from_str(
            r#"{"replace_start":0,"replace_end":0,"candidates":[],"incomplete":true}"#,
        )
        .unwrap();
        assert!(!old.pending && old.error.is_none());
    }
}
