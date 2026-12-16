//! Manual completion and palette events share the same edit path.
use super::*;
use crate::menu::{self, MenuState, sanitize_text, truncate_to_width};

pub(super) struct Panel<'a> {
    engine: &'a Engine,
    original: Snapshot,
    cwd: &'a Path,
    all: Completion,
    rows: Completion,
    ui: Workbench,
    selected: usize,
    details: bool,
    page: usize,
    filter: String,
}
impl<'a> Panel<'a> {
    pub fn new(engine: &'a Engine, original: Snapshot, cwd: &'a Path, hub: bool) -> Self {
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
            engine.query(&original, cwd)
        };
        let mut panel = Self {
            engine,
            original,
            cwd,
            all,
            rows: Completion::default(),
            ui,
            selected: 0,
            details: false,
            page: 0,
            filter: String::new(),
        };
        panel.refresh();
        panel
    }
    fn refresh(&mut self) {
        self.selected = 0;
        self.page = 0;
        if !self.ui.active {
            self.rows = self.all.clone();
            if !self.filter.is_empty() {
                let q = self.filter.to_lowercase();
                self.rows.candidates.retain(|c| {
                    c.label.to_lowercase().contains(&q) || c.description.to_lowercase().contains(&q)
                });
            }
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
                &self.engine.environment,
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
                .activate(c, &self.engine.environment, &[], self.cwd)?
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
    fn paint(&self, width: u16, height: u16) -> String {
        let width = width.saturating_sub(1).min(400);
        let body = height.saturating_sub(4).min(100) as usize;
        let form = self.ui.form_view(&self.rows.candidates, self.selected);
        let query = self.ui.query().unwrap_or(&self.filter);
        let frame = menu::render_with_state(
            &self.rows.candidates,
            self.selected,
            query,
            width,
            &self.engine.settings,
            MenuState {
                form: form.as_ref(),
                workbench: self.ui.active,
                incomplete: self.rows.pending,
                details: self.details,
                detail_page: self.page,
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
        let clip = |s: &str| truncate_to_width(&sanitize_text(s), width.into());
        let header = if self.ui.active {
            "Blueberry 工作台"
        } else {
            "Blueberry 补全"
        };
        let mut lines = vec![
            clip(&format!("{header}  ›  {}", self.original.line)),
            clip(&format!("› {query}")),
        ];
        lines.extend(frame.lines);
        let len = self.rows.candidates.len();
        let help = if self.ui.fixing() {
            "Tab 填回 · Esc 忽略"
        } else {
            "↑↓ 选择 · Enter 确认 · F1 详情 · Esc 取消"
        };
        lines.push(clip(&format!(
            "{}/{} · {help}",
            (self.selected + 1).min(len),
            len
        )));
        lines.truncate(height.saturating_sub(1) as usize);
        format!("\x1b[H\x1b[J{}", lines.join("\x1b[0m\r\n"))
    }
    pub fn drive(mut self, input: &mut impl BufRead, out: &mut impl Write) -> Result<()> {
        let mut packet = String::new();
        while read_line(input, &mut packet)? {
            let mut fields = packet.splitn(3, '\t');
            let w = fields.next().context("width")?.parse::<u16>()?;
            let h = fields.next().context("height")?.parse::<u16>()?;
            let key = fields.next().context("event")?;
            match key {
                "redraw" => {}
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
                        &mut self.filter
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
                        &mut self.filter
                    };
                    let text = &s[5..];
                    if query.len() + text.len() <= 8192 && !text.chars().any(char::is_control) {
                        query.push_str(text);
                        self.refresh();
                    }
                }
                _ => {}
            }
            writeln!(out, "paint\t{}", serde_json::to_string(&self.paint(w, h))?)?;
        }
        Ok(())
    }
}
