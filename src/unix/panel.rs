//! Manual completion and palette events share the same edit path.
use super::*;
use crate::menu::{self, MenuState, sanitize_text, truncate_to_width};

// A frame is a single protocol line, even when the JSON contains terminal
// escapes and newlines. Reuse storage across redraws and avoid waking the
// client separately for the mode, separator, payload and terminator.
fn send_frame(out: &mut impl Write, frame: &mut Vec<u8>, mode: &str, screen: &str) -> Result<()> {
    frame.clear();
    frame.extend_from_slice(mode.as_bytes());
    frame.push(b'\t');
    serde_json::to_writer(&mut *frame, screen)?;
    frame.push(b'\n');
    out.write_all(frame)?;
    Ok(())
}

pub(super) struct Panel<'a> {
    engine: &'a Engine,
    local: &'a context::Local,
    original: Snapshot,
    cwd: &'a Path,
    all: Completion,
    rows: Completion,
    ui: Workbench,
    parents: Vec<(Snapshot, crate::menu_filter::Filter, usize)>,
    selected: usize,
    details: bool,
    page: usize,
    filter: crate::menu_filter::Filter,
    hits: menu::HitMap,
    click: Option<(usize, std::time::Instant)>,
}
impl<'a> Panel<'a> {
    pub fn new(
        engine: &'a Engine,
        local: &'a context::Local,
        original: Snapshot,
        cwd: &'a Path,
        hub: bool,
    ) -> Self {
        let mut ui = Workbench::default();
        ui.shell = Some(engine.shell);
        let all = if hub {
            ui.open();
            ui.catalog = Some(engine.catalog.clone());
            ui.ranking = crate::hub::intent::Context::new(
                cwd,
                engine.learning.as_ref().map(Learning::snapshot),
            );
            Completion::default()
        } else {
            engine.query_for(&original, cwd, local, None).0
        };
        let mut panel = Self {
            engine,
            local,
            original,
            cwd,
            all,
            rows: Completion::default(),
            ui,
            selected: 0,
            parents: vec![],
            details: false,
            page: 0,
            filter: Default::default(),
            hits: Default::default(),
            click: None,
        };
        panel.refresh();
        panel
    }
    fn query(&self, s: &Snapshot) -> Completion {
        self.engine.query_for(s, self.cwd, self.local, None).0
    }
    fn refresh(&mut self) {
        self.selected = 0;
        self.page = 0;
        if !self.ui.active {
            self.rows = self.filter.apply(&self.all, &self.original.line);
            return;
        }
        if self.ui.loading_values
            && let Some(form) = &mut self.ui.form
            && let Some(field) = form.current()
        {
            let result = crate::hub::parameter_suggestions_in(
                field,
                &form.provider_context(),
                self.cwd,
                &self.engine.session.runtime().vars,
                self.engine.catalog.sources.get(&field.source),
            );
            match result {
                Ok(values) => form.set_values(&field.name.clone(), values),
                Err(message) => self.ui.error = Some(message),
            }
            self.ui.loading_values = false;
        }
        self.rows = self.ui.completion(
            &self.engine.settings,
            &self.original.line,
            self.original.cursor,
            &[],
            false,
            false,
        );
    }
    fn confirm(&mut self, tab: bool) -> Result<Option<Snapshot>> {
        let s = &self.original;
        let row = self.rows.candidates.get(self.selected);
        if !self.ui.active {
            if self.filter.marked() {
                let edit = self.filter.edit(
                    &self.all,
                    &s.line,
                    row,
                    self.engine.settings.completion.append_space,
                )?;
                return Ok(Some(s.accept(s, edit.range, &edit.text)?));
            }
            return row
                .map(|r| self.engine.accept(s, &self.rows, r, self.cwd))
                .transpose();
        }
        let result = if self.ui.fixing() && tab {
            row.and_then(|c| self.ui.confirm_fix(c))
        } else if self.ui.form.is_some() {
            if tab {
                self.ui.complete_field(&self.rows.candidates, self.selected);
                None
            } else {
                self.ui.advance(self.cwd, row)?
            }
        } else if let Some(c) = row {
            self.ui
                .activate(c, &self.engine.session.runtime().vars, &[], self.cwd)?
        } else {
            None
        };
        if let Some(text) = result {
            let edit = self.ui.patch.take().unwrap_or(TextEdit {
                range: Replacement {
                    start: 0,
                    end: s.line.len(),
                },
                text,
            });
            return Ok(Some(s.accept(s, edit.range, &edit.text)?));
        }
        self.refresh();
        Ok(None)
    }
    fn paint(&mut self, width: u16, height: u16) -> String {
        let width = width.saturating_sub(1).min(400);
        let body = height.saturating_sub(4).min(100) as usize;
        let form = self.ui.form_view(&self.rows.candidates, self.selected);
        let query = self.ui.query().unwrap_or(&self.filter.text);
        let en = self.engine.settings.english(&self.original.line);
        let help = if self.details && !self.ui.active {
            crate::inspect::extra(
                &self.original.line,
                self.original.cursor,
                self.rows.candidates.get(self.selected),
                en,
                self.engine.shell,
            )
        } else {
            None
        };
        let frame = menu::render_with_state(
            &self.rows.candidates,
            self.selected,
            query,
            width,
            &self.engine.settings,
            MenuState {
                command: &self.original.line,
                form: form.as_ref(),
                workbench: self.ui.active,
                incomplete: self.rows.pending,
                details: self.details,
                detail_page: self.page,
                context_help: help.as_deref(),
                argument_hint: Some(&self.rows.argument_hint),
                diagnostic: self
                    .ui
                    .error
                    .as_deref()
                    .or(self.rows.error.as_deref())
                    .or_else(|| self.rows.candidates.is_empty().then_some("没有匹配的候选")),
                ..Default::default()
            },
            body,
        );
        self.hits = frame.hits;
        let clip = |s: &str| truncate_to_width(&sanitize_text(s), width.into());
        let header = if en {
            if self.ui.active {
                "Blueberry Workbench"
            } else {
                "Blueberry Complete"
            }
        } else if self.ui.active {
            "Blueberry 工作台"
        } else {
            "Blueberry 补全"
        };
        let mut lines = vec![
            clip(&format!(
                "{header}  ›  {}",
                if self.ui.active {
                    None
                } else {
                    self.filter.preview(
                        &self.all,
                        &self.original.line,
                        self.rows.candidates.get(self.selected),
                        self.engine.settings.completion.append_space,
                    )
                }
                .as_deref()
                .unwrap_or(&self.original.line)
            )),
            if self.ui.active {
                clip(&format!("› {query}"))
            } else {
                clip(&crate::locale::text(en, &self.filter.caption()))
            },
        ];
        lines.extend(frame.lines);
        // A workbench hint names the actual action (edit, inspect or fix).
        // Generic Enter advice would contradict read-only and Tab-only views.
        let shared_controls = frame.has_status
            && (form.is_some() || (self.ui.active && !self.rows.argument_hint.is_empty()));
        if !shared_controls {
            let help = if self.ui.fixing() {
                "Tab 填回 · Esc 忽略"
            } else if self.ui.active {
                "↑↓ 选择 · F1 详情 · Esc 取消"
            } else if frame.has_status {
                "↑↓ 选择 · Tab 填回 · → 下层 · Shift+Tab 返回 · Ctrl+T 多选 · Esc 取消"
            } else {
                "↑↓ 选择 · Tab 填回 · → 下层 · Shift+Tab 返回 · Ctrl+T 多选 · F1 详情 · Esc 取消"
            };
            let help = crate::locale::text(en, help);
            let len = self.rows.candidates.len();
            lines.push(if frame.has_status || len == 0 {
                clip(&help)
            } else {
                clip(&format!(
                    "{}/{} · {help}",
                    (self.selected + 1).min(len),
                    len
                ))
            });
        }
        lines.truncate(height.saturating_sub(1) as usize);
        format!("\x1b[H\x1b[J{}", lines.join("\x1b[0m\r\n"))
    }
    pub fn drive(mut self, input: &mut impl BufRead, out: &mut impl Write) -> Result<()> {
        let mut packet = String::new();
        let mut frame = Vec::new();
        while read_line(input, &mut packet)? {
            let mut fields = packet.splitn(3, '\t');
            let w = fields.next().context("width")?.parse::<u16>()?;
            let h = fields.next().context("height")?.parse::<u16>()?;
            let key = fields.next().context("event")?;
            // A setting may be switched off from a second terminal while
            // this menu is open. Do not keep or apply a revoked selection.
            if !self.ui.active && ros_graph::Graph::has_live(&self.all) {
                if !self.engine.graph.current(None) {
                    self.all = self.query(&self.original);
                    self.refresh();
                    let mode = if self.all.pending { "loading" } else { "paint" };
                    send_frame(out, &mut frame, mode, &self.paint(w, h))?;
                    continue;
                } else if key == "watch" {
                    writeln!(out, "watch\t")?;
                    continue;
                }
            }
            let key = if key.starts_with("click:") || key.starts_with("wheel_") {
                let mut parts = key.split(':');
                let action = parts.next().unwrap_or_default();
                let x = parts.next().context("mouse x")?.parse::<usize>()?;
                let y = parts.next().context("mouse y")?.parse::<usize>()?;
                if action == "click" {
                    if let Some(index) =
                        y.checked_sub(2).and_then(|row| self.hits.candidate(x, row))
                    {
                        self.selected = index;
                        if self.ui.form.is_some() {
                            self.ui.focus_field(&self.rows.candidates, index);
                        }
                        let double = self
                            .click
                            .is_some_and(|(i, t)| i == index && t.elapsed().as_millis() < 400);
                        self.click = Some((index, std::time::Instant::now()));
                        if double { "enter" } else { "redraw" }
                    } else {
                        "redraw"
                    }
                } else if self.hits.split.is_some_and(|split| x >= split) {
                    self.details = true;
                    if action == "wheel_up" {
                        "page_up"
                    } else {
                        "page_down"
                    }
                } else if action == "wheel_up" {
                    "prev"
                } else {
                    "next"
                }
            } else {
                self.click = None;
                key
            };
            match key {
                "right"
                    if !self.ui.active
                        && self.filter.text.is_empty()
                        && !self.filter.marked()
                        && self.parents.len() < 16 =>
                {
                    if let Some(row) = self.rows.candidates.get(self.selected)
                        && let Ok(next) = self
                            .filter
                            .edit(&self.all, &self.original.line, Some(row), true)
                            .and_then(|e| self.original.accept(&self.original, e.range, &e.text))
                        && next.line != self.original.line
                    {
                        let mut rows = self.query(&next);
                        if rows.candidates.is_empty()
                            && next.cursor == next.line.len()
                            && next.line.ends_with(' ')
                        {
                            // Ask the spec for flags without committing the synthetic dash.
                            let mut flags = next.clone();
                            flags.line.push('-');
                            flags.cursor += 1;
                            rows = self.query(&flags);
                            rows.replace_end = next.cursor;
                            rows.candidates.retain(|r| {
                                r.replacement.is_none()
                                    && r.kind == crate::model::CandidateKind::Option
                            });
                        }
                        if !rows.candidates.is_empty() {
                            self.parents.push((
                                std::mem::replace(&mut self.original, next),
                                std::mem::take(&mut self.filter),
                                self.selected,
                            ));
                            self.all = rows;
                            self.refresh();
                        }
                    }
                }
                "back" if !self.ui.active && !self.parents.is_empty() => {
                    let (s, f, i) = self.parents.pop().unwrap();
                    self.original = s;
                    self.filter = f;
                    self.all = self.query(&self.original);
                    self.refresh();
                    self.selected = i.min(self.rows.candidates.len().saturating_sub(1));
                }
                "mark" if !self.ui.active => {
                    if let Some(row) = self.rows.candidates.get(self.selected) {
                        self.ui.error = self
                            .filter
                            .toggle(row, &self.original.line)
                            .err()
                            .map(|e| e.to_string());
                        self.rows = self.filter.apply(&self.all, &self.original.line);
                    }
                }
                k if !self.ui.active && self.filter.input(k) => {
                    self.ui.error = None;
                    self.refresh();
                }
                "redraw" => {}
                "refresh" if self.all.pending && !self.ui.active => {
                    self.all = self.query(&self.original);
                    self.refresh();
                }
                "tab" | "enter" => match self.confirm(key == "tab") {
                    Ok(Some(edit)) => {
                        writeln!(
                            out,
                            "edit\t{}\t{}",
                            edit.point(CursorUnit::Character),
                            edit.line
                        )?;
                        return Ok(());
                    }
                    Ok(None) => {}
                    Err(e) => {
                        self.ui.error = Some(e.to_string());
                    }
                },
                "back" if self.ui.active && self.ui.back() => self.refresh(),
                "details" => {
                    self.details = !self.details;
                    self.page = 0;
                }
                "page_down" | "page_up" if self.details => {
                    self.page = if key == "page_down" {
                        self.page.saturating_add(1).min(128)
                    } else {
                        self.page.saturating_sub(1)
                    };
                }
                "prev" | "next" | "page_up" | "page_down" | "back" => {
                    let forward = matches!(key, "next" | "page_down");
                    let step = key
                        .starts_with("page_")
                        .then_some(self.engine.settings.ui.max_rows);
                    let n = self.rows.candidates.len();
                    self.selected = if self.ui.form.is_some() {
                        self.ui
                            .move_form(&self.rows.candidates, self.selected, forward, step)
                    } else if let Some(step) = step {
                        self.ui.page(self.selected, n, step, forward)
                    } else {
                        self.ui.navigate(self.selected, n, forward)
                    };
                    self.page = 0;
                }
                "clear" | "delete" => {
                    let query = if self.ui.active {
                        self.ui.type_text()
                    } else {
                        &mut self.filter.text
                    };
                    if key == "clear" {
                        query.clear()
                    } else {
                        query.pop();
                    }
                    self.refresh();
                }
                s if s.starts_with("type:") => {
                    let query = if self.ui.active {
                        self.ui.type_text()
                    } else {
                        &mut self.filter.text
                    };
                    let text = &s[5..];
                    if query.len() + text.len() <= 8192 && !text.chars().any(char::is_control) {
                        query.push_str(text);
                        self.refresh();
                    }
                }
                _ => {}
            }
            let mode = if self.all.pending && !self.ui.active {
                "loading"
            } else if !self.ui.active && ros_graph::Graph::has_live(&self.all) {
                "watch"
            } else {
                "paint"
            };
            send_frame(out, &mut frame, mode, &self.paint(w, h))?;
        }
        Ok(())
    }
}

#[test]
fn consecutive_frames_preserve_json_framing_and_discard_old_bytes() {
    let mut out = Vec::new();
    let mut scratch = Vec::new();
    let screens = [
        ("loading", "\x1b[H参数\t\"路径\"\r\n🍇"),
        ("watch", "短"),
        ("paint", ""),
    ];
    for (mode, screen) in screens {
        send_frame(&mut out, &mut scratch, mode, screen).unwrap();
    }
    let mut input = out.as_slice();
    let mut packet = String::new();
    for (mode, screen) in screens {
        assert!(read_line(&mut input, &mut packet).unwrap());
        let (actual, json) = packet.split_once('\t').unwrap();
        assert_eq!(actual, mode);
        assert_eq!(serde_json::from_str::<String>(json).unwrap(), screen);
    }
    assert!(!read_line(&mut input, &mut packet).unwrap());
}
