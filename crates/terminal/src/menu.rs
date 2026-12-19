//! Pure ANSI menu rendering.
//!
//! The renderer only returns complete lines. It never emits cursor movement,
//! clears, or terminal queries; the host owns placement and restoration of
//! the overlay.

use std::env;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::config::{Config, UiConfig, is_valid_color};
use crate::model::{Candidate, CandidateKind};

/// A fully rendered menu. `width` is the maximum display width of every line
/// after ANSI sequences are removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HitMap {
    pub first_row: usize,
    pub start: usize,
    pub count: usize,
    pub split: Option<usize>,
    pub width: usize,
}
impl HitMap {
    pub fn candidate(self, x: usize, y: usize) -> Option<usize> {
        let row = y.checked_sub(self.first_row)?;
        (x < self.width && row < self.count && self.split.is_none_or(|split| x < split))
            .then_some(self.start + row)
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuFrame {
    /// The shared renderer already showed position and controls.
    pub has_status: bool,
    pub hits: HitMap,
    pub lines: Vec<String>,
    pub width: u16,
}

/// The host renders a preview for the focused value only. Accepting an
/// item remains the form's job, never the terminal renderer's.
pub struct FormView {
    pub preview: String,
    pub label: String,
    pub position: usize,
    pub count: usize,
}

#[derive(Clone, Copy, Default)]
pub struct MenuState<'a> {
    pub command: &'a str,
    pub form: Option<&'a FormView>,
    pub workbench: bool,
    pub incomplete: bool,
    pub details: bool,
    pub detail_page: usize,
    pub context_help: Option<&'a str>,
    pub argument_hint: Option<&'a str>,
    pub searching: bool,
    pub diagnostic: Option<&'a str>,
}

pub fn render_with_state(
    candidates: &[Candidate],
    selected: usize,
    query: &str,
    available_width: u16,
    config: &Config,
    state: MenuState,
    available_rows: usize,
) -> MenuFrame {
    let english = config.english(if state.command.is_empty() && !state.workbench {
        query
    } else {
        state.command
    });
    let mut translated;
    let candidates = if english {
        translated = candidates.to_vec();
        for row in &mut translated {
            crate::locale::localize(row);
        }
        &translated[..]
    } else {
        candidates
    };
    let hint = state.argument_hint.map(|v| crate::locale::text(english, v));
    let error = state.diagnostic.map(|v| crate::locale::text(english, v));
    let state = MenuState {
        argument_hint: hint.as_deref(),
        diagnostic: error.as_deref(),
        ..state
    };
    if candidates.is_empty() {
        let text = state
            .diagnostic
            .or_else(|| {
                state.incomplete.then_some(if english {
                    "Loading…"
                } else {
                    "正在加载…"
                })
            })
            .or(state.argument_hint.filter(|hint| !hint.is_empty()));
        let Some(text) = text.filter(|_| available_rows > 0 && available_width > 0) else {
            return MenuFrame::default();
        };
        let width = available_width.min(if config.ui.width == 0 {
            100
        } else {
            config.ui.width as u16
        });
        let mut text = truncate_to_width(
            &sanitize_text(&if english {
                std::borrow::Cow::Borrowed(text)
            } else {
                localized_hint(text)
            }),
            usize::from(width),
        );
        text.push_str(&" ".repeat(usize::from(width).saturating_sub(display_width(&text))));
        return MenuFrame {
            has_status: false,
            hits: HitMap::default(),
            lines: vec![paint_span(
                &text,
                FragmentRole::Description,
                false,
                &config.ui,
            )],
            width,
        };
    }
    if let Some(form) = state.form {
        return render_form(
            candidates,
            selected,
            query,
            available_width,
            config,
            state,
            form,
            available_rows,
        );
    }
    let footer_rows = usize::from(config.ui.status_bar)
        + usize::from(state.searching)
        + usize::from(state.argument_hint.is_some_and(|s| !s.is_empty()))
        + if state.details { 4 } else { 0 };
    let border_rows = if config.ui.border == "none" { 0 } else { 2 };
    if available_rows == 0 {
        return MenuFrame::default();
    }
    let border = if available_rows < border_rows + 1 {
        "none"
    } else {
        &config.ui.border
    };
    let max_rows = config.ui.max_rows.min(
        available_rows
            .saturating_sub(footer_rows + border_rows)
            .max(1),
    );
    let mut frame = render_with_layout(
        candidates,
        Some(selected),
        query,
        available_width,
        config,
        Layout {
            max_rows,
            border,
            panel: state.workbench,
            ..Default::default()
        },
    );
    frame.lines.truncate(available_rows);
    let candidate = candidates.get(selected);
    if frame.width == 0 {
        return frame;
    }
    let mut push = |text: &str| {
        if frame.lines.len() < available_rows {
            let text = truncate_to_width(&sanitize_text(text), frame.width as usize);
            let padded = format!(
                "{}{}",
                text,
                " ".repeat((frame.width as usize).saturating_sub(display_width(&text)))
            );
            frame.lines.push(paint_span(
                &padded,
                FragmentRole::Description,
                false,
                &config.ui,
            ));
            true
        } else {
            false
        }
    };
    if let Some(hint) = state.argument_hint.filter(|s| !s.is_empty()) {
        if english {
            push(hint);
        } else {
            push(&localized_hint(hint));
        }
    }
    if state.searching {
        push(&format!(
            "用途搜索 · Tab 插入 · Esc 退出{}",
            candidates
                .get(selected)
                .filter(|c| !c.match_reason.is_empty())
                .map(|c| format!(" · {}", c.match_reason))
                .unwrap_or_default()
        ));
    }
    let Some(candidate) = candidate else {
        return frame;
    };
    if config.ui.status_bar {
        let source = crate::locale::text(english, display_source(&candidate.source));
        if let Some(diagnostic) = state.diagnostic {
            push(diagnostic);
        } else if candidate.match_reason.starts_with("拼写纠正") {
            push(&format!(
                "{}/{} · {} · {}",
                selected + 1,
                candidates.len(),
                candidate.match_reason,
                source
            ));
        } else {
            frame.has_status = push(&format!(
                "{}/{}{} · F1 {} · {}{}",
                selected + 1,
                candidates.len(),
                if state.incomplete {
                    if english {
                        " · Loading"
                    } else {
                        " · 正在加载"
                    }
                } else {
                    ""
                },
                if english { "Details" } else { "详情" },
                source,
                match candidate.kind {
                    CandidateKind::Directory =>
                        if english {
                            " · Browse folder"
                        } else {
                            " · 继续选择路径"
                        },
                    CandidateKind::Subcommand =>
                        if english {
                            " · Subcommands"
                        } else {
                            " · 进入子命令"
                        },
                    CandidateKind::Option if candidate.insert_text.ends_with('=') =>
                        if english {
                            " · Choose value"
                        } else {
                            " · 填写选项值"
                        },
                    _ => "",
                }
            ));
        }
    }
    if state.details {
        push(&format!("{}：{}", candidate.label, candidate.description));
        for line in expanded_lines_for(candidate, frame.width as usize, state.context_help, english)
            .iter()
            .skip(state.detail_page * 3)
            .take(3)
        {
            push(line);
        }
        if candidate.detail.is_empty() && state.context_help.is_none() {
            push(&crate::locale::text(
                english,
                "暂无更多说明；接受候选只插入文本。",
            ));
        }
    }
    frame
}

// Keep provider identifiers and option placeholders stable for JSON consumers.
fn display_source(source: &str) -> &str {
    match source {
        "" => "内置",
        "builtin" => "内置规格",
        "user" => "用户配置",
        "help" => "命令帮助",
        "blueberry:offline" => "离线扩展",
        "git.branch" | "git.branches" => "Git 分支",
        "git.refs" => "Git 引用",
        "cargo.features" => "Cargo 特性",
        "cargo.packages" => "工作区包",
        "npm.scripts" | "pnpm.scripts" | "yarn.scripts" | "bun.scripts" => "项目脚本",
        _ => source,
    }
}

fn localized_hint(text: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    if text.ends_with('>')
        && let Some((prefix, name)) = text.rsplit_once('<')
    {
        let name = match name {
            "VALUE>" => "值",
            "DIR>" | "DIRECTORY>" => "目录",
            "PATH>" => "路径",
            "FILE>" => "文件",
            "MODULE>" => "模块",
            "NAME>" => "名称",
            "BRANCH>" => "分支",
            "PACKAGE>" => "包名",
            "PATTERN>" => "匹配模式",
            _ => return Cow::Borrowed(text),
        };
        return Cow::Owned(format!("{prefix}<{name}>"));
    }
    Cow::Borrowed(text)
}

pub fn detail_lines(candidate: &Candidate, width: usize) -> Vec<String> {
    expanded_lines(candidate, width, None)
}
pub fn expanded_lines(candidate: &Candidate, width: usize, help: Option<&str>) -> Vec<String> {
    expanded_lines_for(candidate, width, help, false)
}
pub fn expanded_lines_for(
    candidate: &Candidate,
    width: usize,
    help: Option<&str>,
    english: bool,
) -> Vec<String> {
    let mut parts = Vec::new();
    if let Some(text) = help {
        parts.push(text.to_owned());
    }
    if !candidate.detail.is_empty() {
        parts.push(candidate.detail.trim().to_owned());
    }
    if !candidate.source.is_empty() {
        let source = display_source(&candidate.source);
        parts.push(if english {
            format!("Source: {}", crate::locale::term(source))
        } else {
            format!("来源：{source}")
        });
    }
    if !candidate.description_source.is_empty() && candidate.description_source != candidate.source
    {
        let source = display_source(&candidate.description_source);
        parts.push(if english {
            format!("Description: {}", crate::locale::term(source))
        } else {
            format!("说明来源：{source}")
        });
    }
    if !candidate.match_reason.is_empty() {
        parts.push(candidate.match_reason.clone());
    }
    let full = parts.join("\n");
    let mut rows = Vec::new();
    wrap_into(&mut rows, &full, width, usize::MAX);
    rows
}

fn wrap_into(rows: &mut Vec<String>, full: &str, width: usize, limit: usize) {
    for line in full.lines() {
        if rows.len() >= limit {
            return;
        }
        let line = sanitize_text(line);
        let mut row = String::new();
        let mut cells = 0;
        for grapheme in line.graphemes(true) {
            let size = display_width(grapheme);
            if cells + size > width.max(1) && !row.is_empty() {
                rows.push(std::mem::take(&mut row));
                if rows.len() >= limit {
                    return;
                }
                cells = 0;
            }
            row.push_str(grapheme);
            cells += size;
        }
        rows.push(row);
    }
}

/// Render a candidate list as a bounded, terminal-safe frame.
///
/// `selected` is clamped to the visible candidate range. When more candidates
/// exist than fit in a page, the page follows the selection while keeping it
/// visible. Candidate text is sanitized before any styling is added, so input
/// cannot inject terminal escapes into the returned frame.
pub fn render(
    candidates: &[Candidate],
    selected: usize,
    query: &str,
    available_width: u16,
    config: &Config,
) -> MenuFrame {
    render_with_layout(
        candidates,
        Some(selected),
        query,
        available_width,
        config,
        Layout {
            max_rows: config.ui.max_rows,
            border: &config.ui.border,
            ..Default::default()
        },
    )
}

#[derive(Default)]
struct Layout<'a> {
    max_rows: usize,
    border: &'a str,
    form: Option<&'a FormView>,
    english: bool,
    title: Option<&'a str>,
    panel: bool,
}

/// Full-screen lists use the same marker, border, widths, colors and
/// documentation pane as the editor. They are not completion result sets.
pub fn panel(
    items: &[Candidate],
    selected: Option<usize>,
    query: &str,
    width: u16,
    rows: usize,
    config: &Config,
) -> MenuFrame {
    let border = if rows < 3 { "none" } else { &config.ui.border };
    let max_rows = rows.saturating_sub(if border == "none" { 0 } else { 2 });
    render_with_layout(
        items,
        selected,
        query,
        width,
        config,
        Layout {
            max_rows,
            border,
            panel: true,
            ..Default::default()
        },
    )
}

/// The selection style is also used by settings actions outside the list.
pub fn action(text: &str, width: usize, selected: bool, ui: &UiConfig) -> String {
    let text = truncate_to_width(&sanitize_text(text), width);
    paint_span(&text, FragmentRole::Base, selected, ui)
}

fn caption(text: &str, width: usize, ui: &UiConfig) -> String {
    let mut line = truncate_to_width(&sanitize_text(text), width);
    line.push_str(&" ".repeat(width.saturating_sub(display_width(&line))));
    paint_span(&line, FragmentRole::Description, false, ui)
}

#[allow(clippy::too_many_arguments)]
fn render_form(
    candidates: &[Candidate],
    selected: usize,
    query: &str,
    width: u16,
    config: &Config,
    state: MenuState<'_>,
    form: &FormView,
    rows: usize,
) -> MenuFrame {
    if width == 0 || rows == 0 {
        return MenuFrame::default();
    }
    let selected = selected.min(candidates.len() - 1);
    let row = &candidates[selected];
    let width = menu_width(width, &config.ui);
    let english = config.english(state.command);
    let full_title = state.argument_hint.unwrap_or_default();
    let compact;
    let title = if full_title.is_empty() || display_width(full_title) + 4 > usize::from(width) {
        compact = format!(
            "{}/{} · {}",
            form.position,
            form.count,
            crate::locale::text(english, &form.label)
        );
        &compact
    } else {
        full_title
    };
    let bordered = config.ui.border != "none" && rows >= 4 && width >= 8;
    let heading = if bordered { 2 } else { usize::from(rows >= 2) };
    let narrow = !config.ui.descriptions || width < 70 || config.ui.max_rows < 3 || rows < 6;
    let extra = usize::from(state.diagnostic.is_some()) + usize::from(state.details || narrow);
    let mut frame = render_with_layout(
        candidates,
        Some(selected),
        query,
        width,
        config,
        Layout {
            max_rows: config
                .ui
                .max_rows
                .min(rows.saturating_sub(heading + 1 + extra).max(1)),
            border: if bordered { &config.ui.border } else { "none" },
            title: Some(title),
            form: Some(form),
            english,
            panel: true,
        },
    );
    let cells = frame.width as usize;
    if !bordered && rows >= 2 {
        frame.hits.first_row += 1;
        frame.lines.insert(0, caption(title, cells, &config.ui));
    }
    let mut push = |text: &str| {
        if frame.lines.len() < rows {
            frame.lines.push(caption(text, cells, &config.ui));
            true
        } else {
            false
        }
    };
    if let Some(error) = state.diagnostic {
        push(error);
    }
    let mut status = if state.incomplete {
        "正在加载 · ".to_owned()
    } else if candidates.len() > 1 {
        format!("{}/{} · ↑↓ 选择 · ", selected + 1, candidates.len())
    } else {
        String::new()
    };
    status.push_str(if form.position == form.count {
        "Enter 确认"
    } else {
        "Enter 下一项"
    });
    if form.position > 1 {
        status.push_str(" · Shift+Tab 上一项");
    }
    if candidates.len() > 1 {
        status.push_str(" · Tab 补全");
    }
    status.push_str(" · F1 详情 · Esc 取消");
    if english {
        status = crate::locale::text(true, &status).into_owned();
    }
    if display_width(&status) > cells {
        let count = if candidates.len() > 1 {
            format!("{}/{} ↑↓ ", selected + 1, candidates.len())
        } else if state.incomplete {
            if english { "Loading " } else { "加载中 " }.into()
        } else {
            String::new()
        };
        let back = if form.position > 1 && cells >= 37 {
            " · ⇧Tab 返回"
        } else {
            ""
        };
        let action = if form.position == form.count {
            "确认"
        } else {
            "继续"
        };
        status = format!("{count}Enter {action}{back} · Esc");
    }
    frame.has_status = push(&crate::locale::text(english, &status));
    if state.details {
        push(&format!(
            "{} · {}",
            crate::locale::text(english, &row.source),
            form.preview
        ));
    } else if narrow {
        push(&format!(
            "{}  {}",
            if english { "Preview" } else { "预览" },
            form.preview
        ));
    }
    frame
}

fn menu_width(available: u16, ui: &UiConfig) -> u16 {
    let desired = if ui.width == 0 { 100 } else { ui.width };
    available.min(desired.min(usize::from(u16::MAX)) as u16)
}

fn render_with_layout(
    candidates: &[Candidate],
    selected: Option<usize>,
    query: &str,
    available_width: u16,
    config: &Config,
    layout: Layout<'_>,
) -> MenuFrame {
    let Layout {
        max_rows,
        border,
        form,
        english,
        title,
        panel,
    } = layout;
    let candidate_count = if panel {
        candidates.len()
    } else {
        candidates.len().min(config.completion.max_results)
    };
    if candidate_count == 0 || available_width == 0 {
        return MenuFrame::default();
    }

    let frame_width = usize::from(menu_width(available_width, &config.ui));
    if frame_width == 0 {
        return MenuFrame::default();
    }

    let focused = selected.is_some();
    let selected = selected.unwrap_or_default().min(candidate_count - 1);
    let page_rows = max_rows.min(candidate_count);
    if page_rows == 0 {
        return MenuFrame::default();
    }

    let page_start = selected
        .saturating_sub(page_rows / 2)
        .min(candidate_count - page_rows);
    let query = sanitize_text(query);

    // A one-column terminal cannot contain a useful border. Falling back to
    // a borderless row keeps the candidate text available at that width.
    let border = border_chars(border);
    let bordered = border.is_some() && frame_width >= 2;
    let content_width = if bordered {
        frame_width.saturating_sub(2)
    } else {
        frame_width
    };

    let mut lines = Vec::with_capacity(page_rows + usize::from(bordered) * 2);
    if let Some(border) = border.filter(|_| bordered) {
        let caption = title
            .map(|s| truncate_to_width(&format!(" {} ", sanitize_text(s)), content_width))
            .unwrap_or_default();
        let top = format!(
            "{}{}{}{}",
            border.top_left,
            caption,
            border
                .horizontal
                .repeat(content_width.saturating_sub(display_width(&caption))),
            border.top_right
        );
        lines.push(paint_fragment(
            &top,
            FragmentRole::Border,
            false,
            &query,
            &config.ui,
        ));
    }

    // Reserve a stable right column when it can hold useful documentation.
    // Both columns are measured in terminal cells, before painting ANSI.
    let active = &candidates[selected];
    let split = config.ui.descriptions
        && ((form.is_some() && content_width >= 68 && max_rows >= 3)
            || (form.is_none()
                && content_width >= if panel { 76 } else { 96 }
                && max_rows >= 3
                && (!active.description.is_empty() || !active.detail.is_empty())));
    let height = if split && panel {
        page_rows.max(max_rows.min(if form.is_some() { 5 } else { 8 }))
    } else if split {
        page_rows.max(3)
    } else {
        page_rows
    };
    let left = if split {
        content_width * 47 / 100
    } else {
        content_width
    };
    let right = content_width.saturating_sub(left + 3);
    let mut notes = Vec::new();
    let mut compact;
    let list_ui = if split {
        compact = config.ui.clone();
        compact.descriptions = false;
        if let Some(form) = form {
            let value = if !active.insert_text.is_empty() {
                active.insert_text.as_str()
            } else if matches!(active.label.as_str(), "跳过此项" | "Skip this field") {
                &active.label
            } else if english {
                "Waiting for input"
            } else {
                "待输入"
            };
            wrap_into(
                &mut notes,
                &format!("{}{value}", if english { "Current: " } else { "当前值：" }),
                right,
                height.saturating_sub(2).max(1),
            );
            let info = if active.description.is_empty() {
                if english {
                    crate::locale::term(&active.source)
                } else {
                    &active.source
                }
            } else {
                &active.description
            };
            if notes.len() + 2 < height {
                notes.push(truncate_to_width(&sanitize_text(info), right));
            }
            wrap_into(
                &mut notes,
                &format!(
                    "{}  {}",
                    if english { "Preview" } else { "预览" },
                    form.preview
                ),
                right,
                height,
            );
        } else {
            notes.push(truncate_to_width(&sanitize_text(&active.label), right));
            for (index, text) in [&active.description, &active.detail, &active.match_reason]
                .into_iter()
                .enumerate()
            {
                if notes.len() >= height {
                    break;
                }
                let text = if index == 1 {
                    text.strip_prefix(active.description.trim_end_matches('。'))
                        .map(|rest| rest.trim_start_matches('。').trim_start())
                        .unwrap_or(text)
                } else {
                    text
                };
                if text.is_empty() {
                    continue;
                }
                wrap_into(&mut notes, text, right, height);
            }
        }
        &compact
    } else if form.is_some() {
        compact = config.ui.clone();
        compact.descriptions = false;
        &compact
    } else {
        &config.ui
    };
    let label_column = candidates[page_start..page_start + page_rows]
        .iter()
        .map(|c| display_width(&c.label))
        .max()
        .unwrap_or(0)
        .min(content_width.saturating_sub(8) / 2);
    for index in 0..height {
        let mut row = if index < page_rows {
            render_candidate(
                &candidates[page_start + index],
                focused && page_start + index == selected,
                &query,
                left,
                list_ui,
                label_column,
            )
        } else {
            " ".repeat(left)
        };
        if split {
            row.push_str(&paint_span(" │ ", FragmentRole::Border, false, &config.ui));
            let text = notes.get(index).map(String::as_str).unwrap_or("");
            let pad = right.saturating_sub(display_width(text));
            row.push_str(&paint_span(
                &format!("{text}{}", " ".repeat(pad)),
                if index == 0 {
                    FragmentRole::Base
                } else {
                    FragmentRole::Description
                },
                false,
                &config.ui,
            ));
        }
        if let Some(border) = border.filter(|_| bordered) {
            let mut line = String::new();
            line.push_str(&paint_fragment(
                border.vertical,
                FragmentRole::Border,
                false,
                &query,
                &config.ui,
            ));
            line.push_str(&row);
            line.push_str(&paint_fragment(
                border.vertical,
                FragmentRole::Border,
                false,
                &query,
                &config.ui,
            ));
            lines.push(line);
        } else {
            lines.push(row);
        }
    }

    if let Some(border) = border.filter(|_| bordered) {
        let bottom = format!(
            "{}{}{}",
            border.bottom_left,
            border.horizontal.repeat(content_width),
            border.bottom_right
        );
        lines.push(paint_fragment(
            &bottom,
            FragmentRole::Border,
            false,
            &query,
            &config.ui,
        ));
    }

    MenuFrame {
        has_status: false,
        hits: HitMap {
            first_row: usize::from(bordered),
            start: page_start,
            count: page_rows,
            width: frame_width,
            split: split.then_some(left + usize::from(bordered) + 1),
        },
        lines,
        width: frame_width as u16,
    }
}

/// Render a small themed preview useful for configuration UIs and diagnostics.
pub fn preview(config: &Config) -> String {
    let candidates = [
        Candidate {
            label: "Get-ChildItem".to_owned(),
            insert_text: "Get-ChildItem".to_owned(),
            description: "列出目录中的项目".to_owned(),
            kind: CandidateKind::Cmdlet,
            ..Default::default()
        },
        Candidate {
            label: "Get-Content".to_owned(),
            insert_text: "Get-Content".to_owned(),
            description: "读取文件内容".to_owned(),
            kind: CandidateKind::Cmdlet,
            ..Default::default()
        },
    ];
    let mut previews = Vec::new();
    for style in ["unicode", "nerd"] {
        let mut config = config.clone();
        config.ui.icon_style = style.into();
        previews.push(format!(
            "{style}\n{}",
            render(&candidates, 0, "Get-", 60, &config).lines.join("\n")
        ));
    }
    previews.join("\n")
}

#[derive(Copy, Clone)]
struct BorderChars {
    top_left: &'static str,
    top_right: &'static str,
    bottom_left: &'static str,
    bottom_right: &'static str,
    horizontal: &'static str,
    vertical: &'static str,
}

fn border_chars(border: &str) -> Option<BorderChars> {
    match border {
        "rounded" => Some(BorderChars {
            top_left: "╭",
            top_right: "╮",
            bottom_left: "╰",
            bottom_right: "╯",
            horizontal: "─",
            vertical: "│",
        }),
        "square" => Some(BorderChars {
            top_left: "┌",
            top_right: "┐",
            bottom_left: "└",
            bottom_right: "┘",
            horizontal: "─",
            vertical: "│",
        }),
        _ => None,
    }
}

#[derive(Copy, Clone)]
enum FragmentRole {
    Base,
    Icon(CandidateKind),
    Description,
    Match,
    Border,
}

fn render_candidate(
    candidate: &Candidate,
    selected: bool,
    query: &str,
    width: usize,
    ui: &UiConfig,
    label_column: usize,
) -> String {
    let marker = if selected { "› " } else { "  " };
    let mut prefix = if display_width(marker) <= width {
        marker.to_owned()
    } else {
        String::new()
    };

    if ui.icons {
        let with_icon = format!("{marker}{} ", kind_icon(&candidate.kind, &ui.icon_style));
        if display_width(&with_icon) <= width {
            prefix = with_icon;
        }
    }

    let label = sanitize_text(&candidate.label);
    let description = if ui.descriptions {
        sanitize_text(&candidate.description)
    } else {
        String::new()
    };
    let prefix_width = display_width(&prefix);
    let text_width = width.saturating_sub(prefix_width);
    let separator = "  ";
    let separator_width = display_width(separator);

    let (label, description) = if ui.descriptions
        && !description.is_empty()
        // Descriptions at this width tend to leave too little room for the
        // label and are less useful than a clean single-column menu.
        && text_width >= 24
    {
        let minimum_description_width = 3;
        let label_budget = label_column
            .min(text_width.saturating_sub(separator_width + minimum_description_width));
        let label = truncate_to_width(&label, label_budget);
        let label = format!(
            "{}{}",
            label,
            " ".repeat(label_budget.saturating_sub(display_width(&label)))
        );
        let remaining = text_width.saturating_sub(display_width(&label) + separator_width);
        let description = truncate_to_width(&description, remaining);
        if description.is_empty() {
            (label, String::new())
        } else {
            (label, description)
        }
    } else {
        (truncate_to_width(&label, text_width), String::new())
    };

    let mut rendered = String::new();
    rendered.push_str(&paint_fragment(
        &prefix,
        FragmentRole::Icon(candidate.kind),
        selected,
        query,
        ui,
    ));
    rendered.push_str(&paint_fragment(
        &label,
        FragmentRole::Base,
        selected,
        query,
        ui,
    ));

    if !description.is_empty() {
        rendered.push_str(&paint_fragment(
            separator,
            FragmentRole::Description,
            selected,
            query,
            ui,
        ));
        rendered.push_str(&paint_fragment(
            &description,
            FragmentRole::Description,
            selected,
            query,
            ui,
        ));
    }

    let visible_width = display_width(&prefix)
        + display_width(&label)
        + if description.is_empty() {
            0
        } else {
            separator_width + display_width(&description)
        };
    if visible_width < width {
        rendered.push_str(&paint_fragment(
            &" ".repeat(width - visible_width),
            FragmentRole::Base,
            selected,
            query,
            ui,
        ));
    }
    rendered
}

fn kind_icon(kind: &CandidateKind, style: &str) -> &'static str {
    if style == "nerd" {
        return match kind {
            CandidateKind::Command => "\u{ea85}",
            CandidateKind::Alias => "\u{eb15}",
            CandidateKind::Function => "\u{ea8c}",
            CandidateKind::Cmdlet => "\u{eb5f}",
            CandidateKind::Subcommand => "\u{ea9c}",
            CandidateKind::Option => "\u{eb52}",
            CandidateKind::File => "\u{ea7b}",
            CandidateKind::Directory => "\u{ea83}",
            CandidateKind::Value => "\u{ea90}",
        };
    }

    match kind {
        CandidateKind::Command => "⌘",
        CandidateKind::Alias => "≈",
        CandidateKind::Function => "ƒ",
        CandidateKind::Cmdlet => "◇",
        CandidateKind::Subcommand => "↳",
        CandidateKind::Option => "−",
        CandidateKind::File => "□",
        CandidateKind::Directory => "▰",
        CandidateKind::Value => "•",
    }
}

fn paint_fragment(
    text: &str,
    role: FragmentRole,
    selected: bool,
    query: &str,
    ui: &UiConfig,
) -> String {
    if text.is_empty() {
        return String::new();
    }

    let matches = if matches!(role, FragmentRole::Border) {
        Vec::new()
    } else {
        find_matches(text, query)
    };
    if matches.is_empty() {
        return paint_span(text, role, selected, ui);
    }

    let mut rendered = String::new();
    let mut cursor = 0;
    for (start, end) in matches {
        if start > cursor {
            rendered.push_str(&paint_span(&text[cursor..start], role, selected, ui));
        }
        rendered.push_str(&paint_span(
            &text[start..end],
            FragmentRole::Match,
            selected,
            ui,
        ));
        cursor = end;
    }
    if cursor < text.len() {
        rendered.push_str(&paint_span(&text[cursor..], role, selected, ui));
    }
    rendered
}

fn paint_span(text: &str, role: FragmentRole, selected: bool, ui: &UiConfig) -> String {
    if text.is_empty() || no_color() {
        return text.to_owned();
    }

    let prefix = style_prefix(role, selected, ui);
    if prefix.is_empty() {
        text.to_owned()
    } else {
        format!("{prefix}{text}\x1b[0m")
    }
}

fn style_prefix(role: FragmentRole, selected: bool, ui: &UiConfig) -> String {
    let mut codes = Vec::new();

    match role {
        FragmentRole::Icon(kind) => {
            let color = match kind {
                CandidateKind::Directory | CandidateKind::Subcommand => &ui.match_color,
                CandidateKind::File | CandidateKind::Value => &ui.description_color,
                _ => &ui.border_color,
            };
            push_color_code(
                &mut codes,
                38,
                if selected {
                    &ui.selected_foreground
                } else {
                    color
                },
            );
            push_color_code(
                &mut codes,
                48,
                if selected {
                    &ui.selected_background
                } else {
                    &ui.background
                },
            );
        }
        FragmentRole::Base => {
            push_color_code(
                &mut codes,
                38,
                if selected {
                    &ui.selected_foreground
                } else {
                    &ui.foreground
                },
            );
            push_color_code(
                &mut codes,
                48,
                if selected {
                    &ui.selected_background
                } else {
                    &ui.background
                },
            );
        }
        FragmentRole::Description => {
            // The muted text colour belongs to the unselected background.
            let color = if selected {
                &ui.selected_foreground
            } else {
                &ui.description_color
            };
            push_color_code(&mut codes, 38, color);
            push_color_code(
                &mut codes,
                48,
                if selected {
                    &ui.selected_background
                } else {
                    &ui.background
                },
            );
        }
        FragmentRole::Match => {
            let emphasize = selected
                && (matches!(ui.theme.as_str(), "light" | "high_contrast")
                    || (ui.theme == "terminal" && ui.match_color == "default"));
            let color = if emphasize {
                &ui.selected_foreground
            } else {
                &ui.match_color
            };
            push_color_code(&mut codes, 38, color);
            push_color_code(
                &mut codes,
                48,
                if selected {
                    &ui.selected_background
                } else {
                    &ui.background
                },
            );
            if emphasize || ui.match_color == "default" {
                codes.push("1".to_owned());
            }
        }
        FragmentRole::Border => {
            push_color_code(&mut codes, 38, &ui.border_color);
        }
    }

    if codes.is_empty() {
        String::new()
    } else {
        format!("\x1b[{}m", codes.join(";"))
    }
}

fn push_color_code(codes: &mut Vec<String>, mode: u8, value: &str) {
    if let Some((red, green, blue)) = parse_color(value) {
        codes.push(format!("{mode};2;{red};{green};{blue}"));
    }
}

fn parse_color(value: &str) -> Option<(u8, u8, u8)> {
    if !is_valid_color(value) || value == "default" {
        return None;
    }
    Some((
        u8::from_str_radix(&value[1..3], 16).ok()?,
        u8::from_str_radix(&value[3..5], 16).ok()?,
        u8::from_str_radix(&value[5..7], 16).ok()?,
    ))
}

fn no_color() -> bool {
    env::var_os("NO_COLOR").is_some()
}

fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

pub fn truncate_to_width(text: &str, width: usize) -> String {
    if display_width(text) <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    if width == 1 {
        return "…".to_owned();
    }

    let mut result = take_to_width(text, width - 1);
    result.push('…');
    result
}

fn take_to_width(text: &str, width: usize) -> String {
    let mut result = String::new();
    let mut used = 0;
    for grapheme in UnicodeSegmentation::graphemes(text, true) {
        let grapheme_width = display_width(grapheme);
        if used + grapheme_width > width {
            break;
        }
        result.push_str(grapheme);
        used += grapheme_width;
    }
    result
}

/// Remove terminal control sequences and map remaining control characters to
/// spaces. ANSI styling is added only by this module after sanitization.
pub fn sanitize_text(text: &str) -> String {
    let mut chars = text.chars().peekable();
    let mut sanitized = String::with_capacity(text.len());

    while let Some(character) = chars.next() {
        if character != '\x1b' {
            if character.is_control() {
                sanitized.push(' ');
            } else {
                sanitized.push(character);
            }
            continue;
        }

        match chars.next() {
            Some('[') => {
                // CSI sequences end at an ASCII byte in the final-byte range.
                for sequence_character in chars.by_ref() {
                    if sequence_character.is_ascii() && ('@'..='~').contains(&sequence_character) {
                        break;
                    }
                }
            }
            Some(']') => {
                // OSC sequences terminate with BEL or ST (ESC followed by \).
                let mut escaped = false;
                for sequence_character in chars.by_ref() {
                    if sequence_character == '\x07' {
                        break;
                    }
                    if escaped {
                        escaped = false;
                        if sequence_character == '\\' {
                            break;
                        }
                    } else if sequence_character == '\x1b' {
                        escaped = true;
                    }
                }
            }
            Some(_) | None => {}
        }
    }

    sanitized
}

/// Find non-overlapping, case-insensitive matches while retaining byte spans
/// into the original UTF-8 text for safe styling.
fn find_matches(text: &str, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    if !query.contains("**") && (query.starts_with('^') || query.contains('*')) {
        let parts = if let Some(q) = query.strip_prefix('*') {
            q.chars()
                .filter(|c| *c != '*')
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
        } else {
            query
                .trim_start_matches('^')
                .split('*')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let mut spans = Vec::new();
        let mut offset = 0;
        for part in parts {
            let Some(&(a, b)) = find_matches(&text[offset..], &part).first() else {
                return vec![];
            };
            spans.push((offset + a, offset + b));
            offset += b;
        }
        return spans;
    }
    let folded_query = query.to_lowercase();
    if folded_query.is_empty() {
        return Vec::new();
    }

    let mut folded_text = String::new();
    let mut folded_boundary = vec![0usize];
    for (original_start, character) in text.char_indices() {
        let original_end = original_start + character.len_utf8();
        let folded_piece = character.to_lowercase().collect::<String>();
        folded_text.push_str(&folded_piece);
        while folded_boundary.len() < folded_text.len() {
            folded_boundary.push(original_start);
        }
        folded_boundary.push(original_end);
    }

    folded_text
        .match_indices(&folded_query)
        .filter_map(|(folded_start, matched)| {
            let folded_end = folded_start + matched.len();
            let original_start = *folded_boundary.get(folded_start)?;
            let original_end = *folded_boundary.get(folded_end)?;
            (original_start < original_end).then_some((original_start, original_end))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn candidate(label: &str, description: &str) -> Candidate {
        Candidate {
            label: label.to_owned(),
            insert_text: label.to_owned(),
            description: description.to_owned(),
            kind: CandidateKind::Command,
            ..Default::default()
        }
    }

    fn strip_ansi(text: &str) -> String {
        let mut output = String::new();
        let mut chars = text.chars().peekable();
        while let Some(character) = chars.next() {
            if character != '\x1b' {
                output.push(character);
                continue;
            }
            if chars.next() != Some('[') {
                continue;
            }
            for sequence_character in chars.by_ref() {
                if sequence_character.is_ascii() && ('@'..='~').contains(&sequence_character) {
                    break;
                }
            }
        }
        output
    }

    #[test]
    fn form_dropdown_keeps_the_selected_row_visible_and_sanitizes_the_preview() {
        let mut config = Config::default();
        config.completion.max_results = 4;
        config.ui.max_rows = 6;
        let rows: Vec<_> = (0..21)
            .map(|i| candidate(&format!("分支-{i:02}"), ""))
            .collect();
        let view = FormView {
            preview: "git switch 分支-20\x1b]0;injected\x07".into(),
            position: 2,
            count: 3,
            label: "目标分支".into(),
        };
        let state = MenuState {
            form: Some(&view),
            argument_hint: Some("填写参数：目标分支 · 参数 2/3 · 必填"),
            ..Default::default()
        };
        for border in ["rounded", "square", "none"] {
            config.ui.border = border.into();
            for width in [0, 1, 3, 7, 8, 24, 37, 58, 69, 70, 96, 120] {
                for height in 0..13 {
                    let frame = render_with_state(&rows, 20, "", width, &config, state, height);
                    assert!(frame.lines.len() <= height && frame.width <= width);
                    let lines: Vec<_> = frame.lines.iter().map(|s| strip_ansi(s)).collect();
                    assert!(
                        lines
                            .iter()
                            .all(|line| display_width(line) <= usize::from(frame.width)
                                && !line.contains('\x07'))
                    );
                    if height >= 5 && width >= 24 {
                        assert!(
                            lines
                                .iter()
                                .any(|l| l.contains("2/3") && l.contains("目标分支")),
                            "{lines:?}"
                        );
                        assert!(
                            lines
                                .iter()
                                .any(|l| l.contains('›') && l.contains("分支-20")),
                            "{lines:?}"
                        );
                        assert!(lines.iter().any(|l| l.contains("21/21")), "{lines:?}");
                    }
                    if height >= 7 && width >= 70 {
                        assert!(
                            lines.iter().any(|l| l.contains("当前值：分支-20")),
                            "{lines:?}"
                        );
                        assert!(
                            lines.iter().any(|l| l.contains("git switch 分支-20")),
                            "{lines:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn localized_sources_and_hints_do_not_change_command_text() {
        let mut item = candidate("-Path", "路径");
        item.source = "builtin".into();
        item.description_source = "user".into();
        let details = detail_lines(&item, 90);
        assert_eq!(details, ["来源：内置规格", "说明来源：用户配置"]);
        assert_eq!(item.source, "builtin");
        assert_eq!(
            localized_hint("Get-Content -Path <PATH>"),
            "Get-Content -Path <路径>"
        );
        assert_eq!(
            localized_hint("Value <PATH> argument"),
            "Value <PATH> argument"
        );
    }

    #[test]
    fn unicode_rows_are_bounded_and_have_the_declared_width() {
        let mut config = Config::default();
        config.ui.border = "none".to_owned();
        config.ui.icons = false;
        let frame = render(&[candidate("中文文件", "宽字符说明")], 0, "文", 18, &config);

        assert_eq!(frame.width, 18);
        assert_eq!(frame.lines.len(), 1);
        assert_eq!(
            display_width(&strip_ansi(&frame.lines[0])),
            frame.width as usize
        );
    }

    #[test]
    fn wide_panel_uses_cell_width_and_sanitizes_notes() {
        let mut data = vec![
            candidate("run", "运行测试"),
            candidate("build", "构建项目"),
            candidate("test", "运行全部测试"),
        ];
        data[1].detail = "示例 \x1b[2J cargo build --release".into();
        let frame = render_with_state(
            &data,
            1,
            "b",
            126,
            &Config::default(),
            MenuState::default(),
            9,
        );
        let text = frame.lines.join("\n");
        assert!(
            text.contains("构建项目") && text.contains("cargo build") && !text.contains("\x1b[2J")
        );
        assert!(
            frame
                .lines
                .iter()
                .all(|s| display_width(&strip_ansi(s)) == usize::from(frame.width))
        );
    }

    #[test]
    fn narrow_terminals_hide_descriptions_without_panicking() {
        let mut config = Config::default();
        config.ui.border = "rounded".to_owned();
        for width in 1..=8 {
            let frame = render(
                &[candidate(
                    "a very long label",
                    "a description that can be shortened",
                )],
                0,
                "",
                width,
                &config,
            );
            assert!(frame.width <= width);
            for line in &frame.lines {
                assert!(display_width(&strip_ansi(line)) <= frame.width as usize);
            }
        }
    }

    #[test]
    fn chinese_description_truncates_by_terminal_cells_and_can_be_hidden() {
        let mut config = Config::default();
        config.ui.icons = false;
        let item = candidate("--release", "使用发布配置构建，默认启用优化");
        for width in 32..=48 {
            let frame = render(std::slice::from_ref(&item), 0, "", width, &config);
            let visible: Vec<_> = frame.lines.iter().map(|line| strip_ansi(line)).collect();
            assert!(visible.iter().any(|line| line.contains("使用")));
            assert!(
                visible
                    .iter()
                    .all(|line| display_width(line) == usize::from(frame.width))
            );
            assert!(!visible.iter().any(|line| line.contains('�')));
        }
        config.ui.descriptions = false;
        let frame = render(&[item], 0, "", 48, &config);
        assert!(!frame.lines.join("").contains("使用"));
    }

    #[test]
    fn labels_and_descriptions_cannot_inject_escapes() {
        let mut config = Config::default();
        config.ui.border = "none".to_owned();
        let frame = render(
            &[candidate(
                "ok\x1b[31mBAD\x1b[0m\nnext",
                "desc\x1b]0;title\x07",
            )],
            0,
            "",
            60,
            &config,
        );
        let plain = strip_ansi(&frame.lines[0]);
        assert!(!plain.contains('\x1b'));
        assert!(plain.contains("okBAD"));
        assert!(plain.contains("next"));
    }

    #[test]
    fn selected_descriptions_and_light_matches_use_selection_colors() {
        for theme in ["dark", "light", "high_contrast"] {
            let mut cfg = Config::default();
            cfg.ui.theme = theme.into();
            cfg.apply_theme(None);
            let selected = style_prefix(FragmentRole::Base, true, &cfg.ui);
            assert_eq!(
                style_prefix(FragmentRole::Description, true, &cfg.ui),
                selected
            );
            if theme != "dark" {
                let prefix = style_prefix(FragmentRole::Match, true, &cfg.ui);
                assert_eq!(prefix, format!("{};1m", selected.trim_end_matches('m')));
            }
        }
    }

    #[test]
    fn terminal_palette_preserves_native_text_and_emphasizes_matches() {
        let mut cfg = Config::default();
        cfg.ui.theme = "terminal".into();
        cfg.apply_theme(None);
        assert_eq!(style_prefix(FragmentRole::Description, false, &cfg.ui), "");
        assert_eq!(style_prefix(FragmentRole::Match, false, &cfg.ui), "\x1b[1m");
        let selected = style_prefix(FragmentRole::Match, true, &cfg.ui);
        assert_eq!(selected, "\x1b[38;2;255;255;255;48;2;38;79;120;1m");
    }

    #[test]
    fn selected_page_follows_selection_and_matches_are_styled() {
        let mut config = Config::default();
        config.ui.theme = "dark".into();
        config.apply_theme(None);
        config.ui.border = "none".to_owned();
        config.ui.max_rows = 2;
        let candidates = (0..5)
            .map(|index| candidate(&format!("item{index}"), "entry"))
            .collect::<Vec<_>>();
        let frame = render(&candidates, 4, "item", 30, &config);
        let plain = frame
            .lines
            .iter()
            .map(|line| strip_ansi(line))
            .collect::<Vec<_>>();
        assert_eq!(plain.len(), 2);
        assert!(plain.iter().any(|line| line.contains("item4")));
        if !no_color() {
            assert!(
                frame
                    .lines
                    .iter()
                    .any(|line| line.contains("38;2;255;204;102"))
            );
        }
    }

    #[test]
    fn invalid_manual_color_does_not_become_terminal_control_data() {
        let mut config = Config::default();
        config.ui.border = "none".to_owned();
        config.ui.foreground = "\x1b[31m".to_owned();
        let frame = render(&[candidate("safe", "")], 0, "", 12, &config);
        assert!(!frame.lines[0].contains("31m"));
    }

    #[test]
    fn details_and_loading_fit_small_viewports() {
        let config = Config::default();
        let mut item = candidate("--features", "启用指定功能");
        item.source = "Cargo.toml".into();
        item.detail = "格式：a,b\n示例：cargo build --features a,b".into();
        for width in [1, 8, 20, 45, 120] {
            for rows in 0..16 {
                let frame = render_with_state(
                    std::slice::from_ref(&item),
                    0,
                    "",
                    width,
                    &config,
                    MenuState {
                        incomplete: true,
                        details: true,
                        ..Default::default()
                    },
                    rows,
                );
                assert!(frame.lines.len() <= rows);
                assert!(frame.width <= width);
                assert!(
                    frame
                        .lines
                        .iter()
                        .all(|line| display_width(&strip_ansi(line)) <= usize::from(frame.width))
                );
            }
        }
        let frame = render_with_state(
            &[item],
            0,
            "",
            120,
            &config,
            MenuState {
                incomplete: true,
                details: true,
                ..Default::default()
            },
            15,
        );
        let plain = frame.lines.join("\n");
        assert!(plain.contains("正在加载"));
        assert!(plain.contains("格式：a,b"));
        let mut long_source = candidate("cargo", "管理 Rust 项目");
        long_source.source = "C:/very/long/path/".repeat(20);
        let frame = render_with_state(
            &[long_source],
            0,
            "",
            50,
            &config,
            MenuState {
                incomplete: true,
                ..Default::default()
            },
            15,
        );
        let plain = frame.lines.join("\n");
        assert!(plain.contains("正在加载"));
        assert!(plain.contains("F1 详情"));
    }
}

#[cfg(test)]
mod empty_state_tests {
    use super::*;
    #[test]
    fn empty_status_is_bounded_and_never_a_candidate() {
        let config = Config::default();
        for width in [0, 1, 8, 80] {
            for rows in [0, 1, 3] {
                let frame = render_with_state(
                    &[],
                    0,
                    "",
                    width,
                    &config,
                    MenuState {
                        incomplete: true,
                        ..Default::default()
                    },
                    rows,
                );
                assert!(frame.lines.len() <= rows);
                assert!(frame.width <= width);
                if width > 0 && rows > 0 {
                    assert!(!frame.lines.is_empty());
                }
            }
        }
        assert!(
            render_with_state(&[], 0, "", 80, &config, MenuState::default(), 3)
                .lines
                .is_empty()
        );
        let failed = render_with_state(
            &[],
            0,
            "",
            80,
            &config,
            MenuState {
                diagnostic: Some("目录读取失败"),
                ..Default::default()
            },
            1,
        );
        assert_eq!(failed.lines.len(), 1);
    }
}
