//! Host-independent workbench state. Hosts own key decoding, transport and
//! visible-frame authorization; this state never executes a generated command.
use crate::{
    hub::{CommandTemplate, TemplateForm},
    model::{Candidate, Completion, ShellCommand},
};
use anyhow::{Context, Result};
use std::{collections::BTreeMap, path::Path};

#[derive(Default)]
pub(crate) struct Workbench {
    pub active: bool,
    english: bool,
    pub shell: Option<blueberry_cli::Shell>,
    pub(crate) catalog: Option<std::sync::Arc<crate::spec_catalog::Catalog>>,
    pub(crate) ranking: crate::hub::intent::Context,
    pub(crate) last_failed: Option<String>,
    fix_line: Option<String>,
    manual_command: bool,
    model: Option<crate::command::CommandModel>,
    viewing_fields: bool,
    explanations: Option<Vec<Candidate>>,
    project_diagnostics: bool,
    editing: Option<usize>,
    overwrite: bool,
    pub(crate) patch: Option<crate::command::TextEdit>,
    pub input: String,
    pub form: Option<TemplateForm>,
    // The typed filter and the row being previewed are independent.
    chosen: Option<String>,
    pub loading_values: bool,
    pub project: bool,
    pub templates: BTreeMap<String, CommandTemplate>,
    pub error: Option<String>,
    pub generation: u64,
    pub selection: crate::selection::SelectionState,
    pub last_query: String,
}

impl Workbench {
    fn dialect(&self) -> blueberry_cli::Shell {
        self.shell.unwrap_or(blueberry_cli::Shell::Pwsh)
    }
    fn prepare_form(
        &self,
        mut form: TemplateForm,
        env: &BTreeMap<String, String>,
        commands: &[ShellCommand],
        cwd: &Path,
    ) -> TemplateForm {
        if self.dialect().powershell() {
            form.with_shell(env, commands, cwd)
        } else {
            form.argument_mode = crate::command::literal_mode(self.dialect());
            form
        }
    }

    pub fn fixing(&self) -> bool {
        self.fix_line.is_some() || self.manual_command
    }
    pub fn confirm_fix(&self, row: &Candidate) -> Option<String> {
        let line = self.fix_line.as_ref()?;
        crate::fix::rows(line, &self.input, self.dialect(), self.english)
            .into_iter()
            .find(|r| {
                r.id == row.id && r.insert_text == row.insert_text && !r.insert_text.is_empty()
            })
            .map(|r| r.insert_text)
    }
    pub fn completion(
        &mut self,
        settings: &crate::config::Config,
        line: &str,
        cursor: usize,
        history: &[String],
        pending: bool,
        partial: bool,
    ) -> Completion {
        self.english = settings.english(line);
        if self.manual_command {
            return Completion {
                candidates: vec![Candidate {
                    id: "fix:manual".into(),
                    label: "输入出错的命令".into(),
                    description: self.input.clone(),
                    source: "本地修复建议".into(),
                    ..Default::default()
                }],
                argument_hint: "命令 · Enter 继续 · Esc 取消".into(),
                ..Default::default()
            };
        }
        if let Some(line) = &self.fix_line {
            let tail = self
                .input
                .chars()
                .rev()
                .take(36)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>();
            let mut rows = crate::fix::rows(line, &self.input, self.dialect(), self.english);
            if let Some(first) = rows.first_mut() {
                first.detail.push_str(&format!("\n命令  {line}"));
            }
            return Completion {
                candidates: rows,
                argument_hint: format!("修复 · Tab 填回 · Esc 忽略  {tail}"),
                ..Default::default()
            };
        }
        if let Some(form) = &self.form {
            let mut result =
                crate::hub::form_completion_for(form, &self.input, line.len(), self.english);
            result.pending = self.loading_values;
            return result;
        }
        if let Some(rows) = &self.explanations {
            let q = self.input.to_lowercase();
            return Completion {
                candidates: rows
                    .iter()
                    .filter(|c| {
                        c.label.to_lowercase().contains(&q)
                            || c.description.to_lowercase().contains(&q)
                    })
                    .cloned()
                    .collect(),
                argument_hint: format!("命令解释 · Shift+Tab 返回 · Esc 关闭  {}", self.input),
                ..Default::default()
            };
        }
        if self.viewing_fields
            && let Some(model) = &self.model
        {
            let mut candidates = model.field_candidates(self.english);
            let query = self.input.to_lowercase();
            if !query.is_empty() {
                candidates = candidates
                    .into_iter()
                    .zip(&model.fields)
                    .filter(|(c, f)| {
                        c.label.to_lowercase().contains(&query)
                            || c.description.to_lowercase().contains(&query)
                            || f.label.to_lowercase().contains(&query)
                            || f.description.to_lowercase().contains(&query)
                    })
                    .map(|(c, _)| c)
                    .collect();
            }
            return Completion {
                candidates,
                argument_hint: format!(
                    "编辑当前命令 · {} · Enter 修改 · Shift+Tab 返回 · Esc 取消  {}",
                    model.context, self.input
                ),
                ..Default::default()
            };
        }
        let (mut candidates, templates) = crate::hub::search_in(
            settings,
            &self.input,
            history,
            None,
            crate::hub::guided_template(line, cursor),
            &self.ranking,
            crate::hub::GuideView::new(self.dialect(), self.english),
        );
        self.templates = templates;
        if self.input.is_empty() && !line.trim().is_empty() {
            self.model = crate::command::CommandModel::parse_for(
                line,
                cursor,
                self.catalog
                    .as_deref()
                    .unwrap_or_else(|| crate::spec_catalog::Catalog::builtin()),
                self.dialect(),
            );
            if let Some(model) = &self.model
                && !model.fields.is_empty()
            {
                candidates.retain(|c| !c.id.contains("guided:"));
                let missing = model
                    .fields
                    .iter()
                    .find(|field| field.missing && field.editable);
                let label = match missing {
                    Some(f) if f.provider == "cargo.packages" => {
                        "编辑当前命令 · 继续填写 Cargo 包".to_owned()
                    }
                    Some(f) => format!("编辑当前命令 · 继续填写{}", f.label),
                    None => "编辑当前命令".to_owned(),
                };
                candidates.insert(
                    0,
                    Candidate {
                        id: "editor:start".into(),
                        label,
                        description: model.display_description(self.english).into(),
                        detail: line.into(),
                        source: "命令编辑器".into(),
                        ..Default::default()
                    },
                );
            }
        }
        if let Some(model) = &self.model
            && (self.input.is_empty() || "解释当前命令 诊断 explain".contains(&self.input))
        {
            self.project_diagnostics =
                settings.diagnostics.project && settings.dynamic_for(&model.command);
            candidates.insert(
                usize::from(candidates.first().is_some_and(|c| c.id == "editor:start")),
                Candidate {
                    id: "inspect:start".into(),
                    label: "解释当前命令".into(),
                    description: model.display_description(self.english).into(),
                    detail: model.line().into(),
                    source: "语义诊断".into(),
                    ..Default::default()
                },
            )
        }
        if self.input.is_empty()
            || "修复命令 错误 quick fix xf".contains(&self.input.to_lowercase())
        {
            let previous = line.trim().is_empty() && self.last_failed.is_some();
            let index = if !self.input.is_empty() || previous {
                0
            } else if line.trim().is_empty() {
                4.min(candidates.len())
            } else {
                candidates
                    .iter()
                    .take_while(|c| matches!(c.id.as_str(), "inspect:start" | "editor:start"))
                    .count()
            };
            candidates.insert(
                index,
                Candidate {
                    id: "fix:start".into(),
                    label: if previous {
                        "修复上条失败命令"
                    } else {
                        "修复命令 · 粘贴错误信息"
                    }
                    .into(),
                    description: "按 Tab 只填回建议。请先移除报错中的密钥。".into(),
                    detail: "使用本地规则，不自动读取命令输出。".into(),
                    source: "工作台".into(),
                    ..Default::default()
                },
            );
            if !line.trim().is_empty() {
                self.last_failed = Some(line.to_owned());
            }
        }
        let mut hint = "工作台".to_owned();
        if !self.input.is_empty() {
            hint.push_str(" · 搜索：");
            hint.push_str(&self.input);
        }
        if partial {
            hint.push_str(" · 部分历史");
        }
        if candidates.is_empty() {
            hint.push_str(" · 没有匹配项 · Esc 取消");
        } else {
            hint.push_str(" · Enter 选择 · Esc 取消");
        }
        Completion {
            pending: false,
            error: None,
            replace_start: 0,
            replace_end: line.len(),
            candidates,
            incomplete: pending,
            argument_hint: hint,
        }
    }
    pub fn refreshed_selection(
        &mut self,
        previous: Option<&Completion>,
        selected: usize,
        next: &mut Completion,
    ) -> usize {
        if self.form.is_some() {
            if self.input != self.last_query {
                self.chosen = None;
                self.last_query.clone_from(&self.input);
            }
            if let Some(value) = &self.chosen {
                if let Some(index) = next
                    .candidates
                    .iter()
                    .position(|row| &row.insert_text == value)
                {
                    return index;
                }
                self.chosen = None;
            }
            return 0;
        }
        if self.input != self.last_query {
            self.selection.reset();
        }
        self.last_query.clone_from(&self.input);
        self.selection.refresh(previous, selected, next)
    }
    pub fn navigate(&mut self, current: usize, count: usize, forward: bool) -> usize {
        if count == 0 {
            return 0;
        }
        self.selection.navigated();
        if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        }
    }
    pub fn page(&mut self, current: usize, count: usize, rows: usize, forward: bool) -> usize {
        self.selection.navigated();
        if forward {
            current
                .saturating_add(rows.max(1))
                .min(count.saturating_sub(1))
        } else {
            current.saturating_sub(rows.max(1))
        }
    }
    pub fn open(&mut self) {
        let generation = self.generation.wrapping_add(1);
        *self = Self {
            active: true,
            shell: self.shell,
            generation,
            ..Self::default()
        };
    }
    pub fn close(&mut self) {
        let generation = self.generation.wrapping_add(1);
        *self = Self {
            shell: self.shell,
            generation,
            ..Self::default()
        };
    }
    pub fn query(&self) -> Option<&str> {
        self.active.then_some(&self.input)
    }
    pub fn type_text(&mut self) -> &mut String {
        if std::mem::take(&mut self.overwrite) {
            self.input.clear()
        }
        self.chosen = None;
        self.error = None;
        &mut self.input
    }
    pub fn query_mut(&mut self) -> Option<&mut String> {
        self.overwrite = false;
        self.error = None;
        self.chosen = None;
        self.active.then_some(&mut self.input)
    }
    pub fn back(&mut self) -> bool {
        if self.fixing() {
            self.manual_command = false;
            self.fix_line = None;
            self.input.clear();
            self.selection.reset();
            self.error = None;
            self.generation = self.generation.wrapping_add(1);
            return true;
        }
        if self.explanations.take().is_some() || self.viewing_fields || self.editing.is_some() {
            self.overwrite = false;
            self.viewing_fields = self.editing.take().is_some();
            self.form = None;
            self.loading_values = false;
            self.input.clear();
            self.chosen = None;
            self.error = None;
            self.generation = self.generation.wrapping_add(1);
            self.selection.reset();
            return true;
        }
        let Some(form) = self.form.as_mut() else {
            return false;
        };
        if !form.back() {
            return false;
        }
        self.input = form.current_value().to_owned();
        self.chosen = None;
        self.loading_values = form.current().is_some_and(|f| f.needs_values());
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
        true
    }
    /// No field identity or typed prefix changes while browsing, so an
    /// asynchronous refresh cannot turn an arrow key into a new search.
    pub fn move_form(
        &mut self,
        rows: &[Candidate],
        current: usize,
        forward: bool,
        page: Option<usize>,
    ) -> usize {
        if rows.is_empty() {
            return 0;
        }
        let index = if let Some(step) = page {
            self.page(current, rows.len(), step, forward)
        } else {
            self.navigate(current, rows.len(), forward)
        };
        self.chosen = Some(rows[index].insert_text.clone());
        self.error = None;
        index
    }
    #[cfg(unix)]
    pub fn focus_field(&mut self, rows: &[Candidate], index: usize) {
        self.chosen = rows.get(index).map(|c| c.insert_text.clone());
        self.error = None;
    }
    pub fn complete_field(&mut self, rows: &[Candidate], selected: usize) {
        let Some(row) = rows.get(selected) else {
            return;
        };
        // Tab on the editable row completes its best match. A manually
        // highlighted row always wins. No field transition happens here.
        let target = if selected == 0 && !self.input.is_empty() && row.id.starts_with("hub-input:")
        {
            rows.get(1).unwrap_or(row)
        } else {
            row
        };
        self.overwrite = false;
        self.input.clone_from(&target.insert_text);
        self.chosen = None;
        self.error = None;
    }
    pub fn form_view(&self, rows: &[Candidate], selected: usize) -> Option<crate::menu::FormView> {
        let form = self.form.as_ref()?;
        let row = rows.get(selected)?;
        let (position, count) = form.position();
        Some(crate::menu::FormView {
            preview: if let (Some(m), Some(i)) = (&self.model, self.editing) {
                m.preview(i, &row.insert_text, form.argument_mode)
                    .unwrap_or_else(|_| m.line().into())
            } else {
                form.preview_value(&row.insert_text)
            },
            label: form.current()?.label_or_name().to_owned(),
            position,
            count,
        })
    }
    pub fn advance(&mut self, cwd: &Path, shown: Option<&Candidate>) -> Result<Option<String>> {
        let form = self.form.as_ref().context("参数表单尚未打开")?;
        let field = form.current().context("参数表单已经结束")?;
        // Only accept an implicit first suggestion when it has actually
        // reached the screen. A late reply must never replace a literal edit.
        let implicit = shown.filter(|row| {
            ((self.input.is_empty() && field.required && field.default.is_empty())
                || (field.kind == "enum"
                    && !self.input.is_empty()
                    && row
                        .insert_text
                        .to_lowercase()
                        .contains(&self.input.to_lowercase())))
                && row.id == form.value_id(&row.insert_text)
                && field.values.contains(&row.insert_text)
        });
        let value = self
            .chosen
            .as_deref()
            .or_else(|| implicit.map(|row| row.insert_text.as_str()))
            .unwrap_or(&self.input);
        if let (Some(model), Some(index)) = (&self.model, self.editing) {
            let result = (|| {
                let edit = model.edit(index, value, form.argument_mode)?;
                let text = edit.apply(model.line())?;
                self.patch = Some(edit);
                Ok(Some(text))
            })();
            self.error = result.as_ref().err().map(|e: &anyhow::Error| e.to_string());
            return result;
        }
        let result =
            self.form
                .as_mut()
                .context("参数表单尚未打开")?
                .advance(value, self.project, cwd);
        match &result {
            Ok(None) => {
                self.input.clear();
                self.chosen = None;
                self.loading_values = self
                    .form
                    .as_ref()
                    .and_then(|form| form.current())
                    .is_some_and(|f| f.needs_values());
                self.error = None;
                self.generation = self.generation.wrapping_add(1);
            }
            Ok(Some(_)) => self.error = None,
            Err(error) => self.error = Some(format!("{error:#}")),
        }
        result
    }
    pub fn activate(
        &mut self,
        candidate: &Candidate,
        environment: &BTreeMap<String, String>,
        commands: &[ShellCommand],
        cwd: &Path,
    ) -> Result<Option<String>> {
        let project = candidate.id.starts_with("hub:project:");
        let result = (|| {
            if candidate.id.starts_with("fix:") {
                match candidate.id.as_str() {
                    "fix:start" => {
                        self.fix_line = self.last_failed.clone();
                        self.manual_command = self.fix_line.is_none();
                    }
                    "fix:manual" if self.manual_command && !self.input.trim().is_empty() => {
                        self.fix_line = Some(self.input.clone());
                        self.manual_command = false;
                    }
                    _ => return Ok(None),
                }
                self.input.clear();
                self.selection.reset();
                self.generation = self.generation.wrapping_add(1);
                return Ok(None);
            }
            if candidate.id.starts_with("inspect:") {
                if candidate.id == "inspect:start" {
                    let m = self.model.clone().context("待解释命令已变更")?;
                    let mut report =
                        crate::inspect::inspect(m, self.project_diagnostics.then_some(cwd));
                    if self.english {
                        report.english();
                    }
                    self.explanations = Some(report.rows(self.english));
                    self.input.clear();
                    self.selection.reset();
                    self.generation = self.generation.wrapping_add(1);
                }
                return Ok(None);
            }
            if candidate.id.starts_with("editor:") {
                let model = self.model.as_ref().context("当前命令已变更")?;
                self.input.clear();
                self.chosen = None;
                self.selection.reset();
                self.generation = self.generation.wrapping_add(1);
                let index = if candidate.id == "editor:start" {
                    model.fields.iter().position(|f| f.missing && f.editable)
                } else {
                    Some(
                        candidate
                            .id
                            .strip_prefix("editor:field:")
                            .context("无效字段")?
                            .parse()?,
                    )
                };
                let Some(index) = index else {
                    self.viewing_fields = true;
                    return Ok(None);
                };
                let f = model.fields.get(index).context("字段已变更")?;
                anyhow::ensure!(f.editable, "该字段包含表达式或参数含义不确定，已保留原文");
                let mut param = crate::command::CommandModel::parameter(f);
                if self.english {
                    param.label = crate::locale::term(&f.label).into();
                    if f.kind == "switch" {
                        param.values = f
                            .choices
                            .iter()
                            .map(|v| f.display_value(v, true).to_owned())
                            .collect();
                    }
                }
                self.loading_values = param.needs_values();
                let mut form = TemplateForm::new(CommandTemplate {
                    id: format!("editor:{index}"),
                    tokens: vec!["{value}".into()],
                    parameters: vec![param],
                    ..Default::default()
                })?;
                form.edit_context = Some(model.provider_context(f));
                self.form = Some(self.prepare_form(form, environment, commands, cwd));
                self.editing = Some(index);
                self.viewing_fields = false;
                self.overwrite = !f.missing;
                if !f.missing {
                    self.input = f.display_value(&f.value, self.english).into()
                }
                self.project = false;
                return Ok(None);
            }
            if project {
                crate::packs::verify_approval(cwd)?;
            }
            let Some(template) = self.templates.get(&candidate.id).cloned() else {
                return Ok(Some(candidate.insert_text.clone()));
            };
            let form = self.prepare_form(TemplateForm::new(template)?, environment, commands, cwd);
            if form.is_empty() {
                return form.finish().map(Some);
            }
            self.loading_values = form.current().is_some_and(|f| f.needs_values());
            self.chosen = None;
            self.form = Some(form);
            self.project = project;
            self.input.clear();
            self.generation = self.generation.wrapping_add(1);
            Ok(None)
        })();
        self.error = result
            .as_ref()
            .err()
            .map(|error: &anyhow::Error| format!("{error:#}"));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn script_form() -> Result<Workbench> {
        let mut state = Workbench::default();
        state.open();
        state.form = Some(TemplateForm::new(CommandTemplate {
            tokens: vec![
                "npm".into(),
                "run".into(),
                "{script}".into(),
                "{flag}".into(),
            ],
            parameters: vec![
                crate::hub::TemplateParameter {
                    name: "script".into(),
                    label: "项目脚本".into(),
                    kind: "dynamic".into(),
                    required: true,
                    values: vec![
                        "build".into(),
                        "serve dev".into(),
                        "serve dev".into(),
                        "test".into(),
                    ],
                    ..Default::default()
                },
                crate::hub::TemplateParameter {
                    name: "flag".into(),
                    kind: "enum".into(),
                    flag: "--mode".into(),
                    default: "正常".into(),
                    values: vec!["正常".into(), "调试".into()],
                    ..Default::default()
                },
            ],
            ..Default::default()
        })?);
        Ok(state)
    }

    fn refresh(state: &mut Workbench) -> (Completion, usize) {
        let mut completion =
            crate::hub::form_completion(state.form.as_ref().unwrap(), &state.input, 0);
        let active = state.refreshed_selection(None, 0, &mut completion);
        (completion, active)
    }

    #[test]
    fn form_filter_tab_default_back_and_quoted_preview_agree_with_the_edit() -> Result<()> {
        let mut ui = script_form()?;
        ui.query_mut().unwrap().push_str("ERV");
        let (filtered, index) = refresh(&mut ui);
        assert_eq!(filtered.candidates.len(), 2);
        assert_eq!(filtered.candidates[index].insert_text, "ERV");
        ui.complete_field(&filtered.candidates, index);
        let (all, index) = refresh(&mut ui);
        assert_eq!(ui.input, "serve dev");
        assert_eq!(
            ui.form_view(&all.candidates, index).unwrap().preview,
            "npm run 'serve dev'"
        );
        assert!(
            ui.advance(Path::new("."), all.candidates.get(index))?
                .is_none()
        );
        let (mode, index) = refresh(&mut ui);
        assert_eq!(mode.candidates.len(), 2);
        assert!(mode.candidates[index].label.contains("默认值"));
        ui.complete_field(&mode.candidates, index);
        assert_eq!(ui.input, "正常");
        assert!(ui.back());
        assert_eq!(ui.input, "serve dev");
        assert!(ui.advance(Path::new("."), None)?.is_none());
        let (mode, index) = refresh(&mut ui);
        ui.move_form(&mode.candidates, index, true, None);
        let (mode, index) = refresh(&mut ui);
        let preview = ui.form_view(&mode.candidates, index).unwrap().preview;
        assert_eq!(preview, "npm run 'serve dev' --mode '调试'");
        assert_eq!(
            ui.advance(Path::new("."), mode.candidates.get(index))?,
            Some(preview)
        );
        Ok(())
    }

    #[test]
    fn form_pages_keep_identity_across_refresh_and_never_accept_an_unseen_default() -> Result<()> {
        let mut ui = script_form()?;
        let (all, index) = refresh(&mut ui);
        assert_eq!(all.candidates.len(), 3);
        assert!(ui.advance(Path::new("."), None).is_err());
        ui.move_form(&all.candidates, index, true, Some(8));
        ui.form.as_mut().unwrap().set_values(
            "script",
            vec!["test".into(), "serve dev".into(), "build".into()],
        );
        let (reordered, selected) = refresh(&mut ui);
        assert_eq!(reordered.candidates[selected].insert_text, "test");
        assert_eq!(selected, 0);
        assert_eq!(ui.input, "");
        ui.query_mut().unwrap().push_str("custom");
        let (edited, index) = refresh(&mut ui);
        assert_eq!(edited.candidates[index].insert_text, "custom");
        assert!(
            ui.advance(Path::new("."), all.candidates.first())?
                .is_none()
        );
        assert!(ui.back());
        assert_eq!(ui.input, "custom");
        Ok(())
    }

    #[test]
    fn form_errors_back_navigation_and_cancel_share_one_state_contract() -> Result<()> {
        let mut state = Workbench::default();
        state.open();
        let candidate = Candidate {
            id: "fixture".into(),
            ..Default::default()
        };
        state.templates.insert(
            candidate.id.clone(),
            CommandTemplate {
                tokens: vec![
                    "git".into(),
                    "switch".into(),
                    "{branch}".into(),
                    "{path}".into(),
                ],
                parameters: vec![
                    crate::hub::TemplateParameter {
                        name: "branch".into(),
                        kind: "enum".into(),
                        required: true,
                        values: vec!["one".into(), "two".into()],
                        ..Default::default()
                    },
                    crate::hub::TemplateParameter {
                        name: "path".into(),
                        kind: "text".into(),
                        required: true,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        assert!(
            state
                .activate(&candidate, &BTreeMap::new(), &[], Path::new("."))?
                .is_none()
        );
        state.input = "bad".into();
        let generation = state.generation;
        assert!(state.advance(Path::new("."), None).is_err());
        assert_eq!(state.input, "bad");
        assert_eq!(state.generation, generation);
        assert!(state.error.is_some());
        state.input.clear();
        let options = crate::hub::form_completion(state.form.as_ref().unwrap(), "", 0);
        state.move_form(&options.candidates, 0, false, None);
        assert_eq!(state.chosen.as_deref(), Some("two"));
        assert!(state.advance(Path::new("."), None)?.is_none());
        assert!(state.back());
        assert_eq!(state.input, "two");
        let options = crate::hub::form_completion(state.form.as_ref().unwrap(), &state.input, 0);
        state.move_form(&options.candidates, 0, true, None);
        assert_eq!(state.chosen.as_deref(), Some("one"));
        assert!(state.advance(Path::new("."), None)?.is_none());
        state.input = "中文 path".into();
        assert_eq!(
            state.advance(Path::new("."), None)?.as_deref(),
            Some("git switch one '中文 path'")
        );
        state.close();
        assert!(state.query().is_none() && state.form.is_none() && state.templates.is_empty());
        Ok(())
    }
    #[test]
    fn manual_selection_survives_refresh_but_editing_the_search_resets_it() {
        let mut state = Workbench::default();
        state.open();
        let completion = |ids: &[&str]| Completion {
            candidates: ids
                .iter()
                .map(|id| Candidate {
                    id: (*id).into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let previous = completion(&["a", "b"]);
        assert_eq!(state.navigate(0, 2, true), 1);
        let mut next = completion(&["b", "a"]);
        assert_eq!(state.refreshed_selection(Some(&previous), 1, &mut next), 0);
        state.input = "new query".into();
        let mut final_result = completion(&["a", "b"]);
        assert_eq!(
            state.refreshed_selection(Some(&next), 0, &mut final_result),
            0
        );
    }

    #[test]
    fn english_editor_translates_the_field_but_never_the_user_value() -> Result<()> {
        use blueberry_cli::Shell;
        let settings: crate::config::Config =
            toml::from_str("[ui]\nlanguage='zh-CN'\n[tools.docker]\nlanguage='en-US'")?;
        let line = "docker run -p 8080:80 --name 关闭 nginx";
        let dir = tempfile::tempdir()?;
        let env = BTreeMap::new();
        for shell in [
            Shell::Powershell,
            Shell::Pwsh,
            Shell::Bash,
            Shell::Zsh,
            Shell::Fish,
        ] {
            let mut ui = Workbench {
                shell: Some(shell),
                ..Default::default()
            };
            ui.open();
            let rows =
                |ui: &mut Workbench| ui.completion(&settings, line, line.len(), &[], false, false);
            let menu = rows(&mut ui);
            assert_eq!(menu.candidates[0].id, "editor:start");
            assert_eq!(menu.candidates[0].description, "Run a container");
            ui.activate(&menu.candidates[0], &env, &[], dir.path())?;
            let fields = rows(&mut ui);
            let port = &fields.candidates[0];
            assert_eq!(port.label, "Host port  8080");
            assert!(port.description.is_ascii(), "{}", port.description);
            assert!(
                fields
                    .candidates
                    .iter()
                    .any(|c| c.label == "Container name  关闭")
            );
            assert!(
                fields
                    .candidates
                    .iter()
                    .any(|c| c.label == "Run in background  Off")
            );
            for query in ["host", "主机"] {
                ui.input = query.into();
                assert_eq!(rows(&mut ui).candidates[0].id, port.id);
            }
            ui.activate(port, &env, &[], dir.path())?;
            ui.type_text().push_str("3000");
            let form = rows(&mut ui);
            assert!(form.argument_hint.contains("Host port"));
            let expected = "docker run -p 3000:80 --name 关闭 nginx";
            assert_eq!(ui.form_view(&form.candidates, 0).unwrap().preview, expected);
            assert_eq!(
                ui.advance(dir.path(), form.candidates.first())?.as_deref(),
                Some(expected)
            );
        }
        Ok(())
    }

    #[test]
    fn localized_switch_choices_preserve_the_command_and_original_flag() -> Result<()> {
        let config: crate::config::Config = toml::from_str("[ui]\nlanguage='en-US'")?;
        let line = "docker run --name Off nginx";
        let mut ui = Workbench::default();
        ui.open();
        let cwd = tempfile::tempdir()?;
        let rows = |ui: &mut Workbench| ui.completion(&config, line, line.len(), &[], false, false);
        let first = rows(&mut ui);
        ui.activate(&first.candidates[0], &BTreeMap::new(), &[], cwd.path())?;
        let fields = rows(&mut ui);
        let toggle = fields
            .candidates
            .iter()
            .find(|c| c.label.starts_with("Run in background"))
            .unwrap();
        ui.activate(toggle, &BTreeMap::new(), &[], cwd.path())?;
        let options = rows(&mut ui);
        assert_eq!(
            options
                .candidates
                .iter()
                .map(|c| &*c.label)
                .collect::<Vec<_>>(),
            ["Off", "On"]
        );
        ui.move_form(&options.candidates, 0, true, None);
        assert_eq!(
            ui.advance(cwd.path(), options.candidates.get(1))?
                .as_deref(),
            Some("docker run --name Off -d nginx")
        );
        Ok(())
    }
}
