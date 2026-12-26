//! Lossless, cursor-scoped shell bindings. Only literal spans are writable.
use crate::{
    engine::{analyze_quotes, decode_power_shell, lex_line},
    hub::TemplateParameter,
    invocation::{self, ArgumentMode},
    model::{Candidate, InputContext, Replacement},
    spec_catalog::{Catalog, Node, OptionDef, ValueKind, root_is_insensitive},
};
use anyhow::{Result, ensure};
use blueberry_cli::Shell;
use blueberry_parser::unix_line::{self, Dialect};
use serde::Serialize;
pub fn dialect(shell: Shell) -> Option<Dialect> {
    match shell {
        Shell::Bash => Some(Dialect::Bash),
        Shell::Zsh => Some(Dialect::Zsh),
        Shell::Fish => Some(Dialect::Fish),
        _ => None,
    }
}
pub fn literal_mode(shell: Shell) -> ArgumentMode {
    match dialect(shell) {
        Some(Dialect::Fish) => ArgumentMode::Fish,
        Some(_) => ArgumentMode::Posix,
        None => ArgumentMode::PowerShell,
    }
}

fn segment_tokens(line: &str, cursor: usize, d: Dialect) -> Option<Vec<crate::engine::Token>> {
    let tokens = unix_line::words(line, d)?;
    let start = tokens
        .iter()
        .rposition(|w| {
            w.operator
                && matches!(w.raw, "|" | "|&" | "&&" | "||" | ";" | "&")
                && w.start + w.raw.len() <= cursor
        })
        .map_or(0, |i| i + 1);
    let tail = &tokens[start..];
    let end = tail.iter().position(|w| w.operator).unwrap_or(tail.len());
    if tail.get(end).is_some_and(|w| w.start < cursor) {
        return None;
    }
    let segment = &tail[..end];
    // Only unambiguous trailing redirects are outside the editable region.
    if let Some(op) = tail.get(end)
        && matches!(op.raw, ">" | ">>" | "<")
        && (segment.last().is_some_and(|w| {
            w.start + w.raw.len() == op.start && w.raw.bytes().all(|c| c.is_ascii_digit())
        }) || tail.get(end + 1).is_none_or(|w| w.operator)
            || tail.get(end + 2).is_some_and(|w| !w.operator))
    {
        return None;
    }
    let root = unix_line::command_start(segment)?;
    if !segment.get(root)?.literal {
        return None;
    }
    Some(
        segment[root..]
            .iter()
            .map(|w| crate::engine::Token {
                raw: w.raw.into(),
                start: w.start,
                end: w.start + w.raw.len(),
                separator: false,
            })
            .collect(),
    )
}

#[derive(Debug, Clone, Serialize)]
pub struct CommandModel {
    #[serde(skip)]
    builtin: bool,
    #[serde(skip)]
    original: String,
    pub cursor: usize,
    pub command: String,
    pub context: String,
    pub description: String,
    pub segment: Replacement,
    pub fields: Vec<ArgumentBinding>,
    pub arguments: Vec<String>,
    pub examples: Vec<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct ArgumentBinding {
    #[serde(skip)]
    description_key: Option<String>,
    pub label: String,
    pub raw: String,
    pub quote: Option<char>,
    pub option: String,
    pub value: String,
    pub description: String,
    pub span: Replacement,
    pub kind: String,
    pub editable: bool,
    pub missing: bool,
    pub choices: Vec<String>,
    pub provider: String,
    #[serde(skip)]
    pub arg_index: usize,
    #[serde(skip)]
    pub conflicts: Vec<String>,
    #[serde(skip)]
    pub requires: Vec<String>,
    #[serde(skip)]
    pub repeatable: bool,
}
impl ArgumentBinding {
    pub(crate) fn display_value<'a>(&self, value: &'a str, english: bool) -> &'a str {
        if english && self.kind == "switch" {
            crate::locale::term(value)
        } else {
            value
        }
    }
    pub(crate) fn display_description(&self, english: bool) -> &str {
        if !self.editable {
            return if english {
                "Read-only. The original text will be preserved."
            } else {
                "只读，保留原文"
            };
        }
        if english && let Some(id) = &self.description_key {
            if self.description == "仅指定容器端口，主机端口由 Docker 分配" {
                return crate::locale::term(&self.description);
            }
            if let Some(description) = crate::locale::builtin_description(id, &self.description) {
                return description;
            }
        }
        &self.description
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct TextEdit {
    pub range: Replacement,
    pub text: String,
}
impl TextEdit {
    pub fn apply(&self, line: &str) -> Result<String> {
        ensure!(
            line.get(self.range.start..self.range.end).is_some(),
            "编辑范围不在当前命令内"
        );
        Ok(format!(
            "{}{}{}",
            &line[..self.range.start],
            self.text,
            &line[self.range.end..]
        ))
    }
}

fn literal(raw: &str) -> bool {
    let (quote, closed) = analyze_quotes(raw);
    if raw.contains(['\n', '\r', '\x60']) || raw.starts_with('@') {
        return false;
    }
    match quote {
        None => !raw.contains(['$', ',', '{', '}']),
        Some(b'\'') => {
            closed
                && raw.starts_with('\'')
                && raw.ends_with('\'')
                && !raw[1..raw.len() - 1].replace("''", "").contains('\'')
        }
        _ => {
            closed
                && raw.starts_with('"')
                && raw.ends_with('"')
                && !raw.contains('$')
                && !raw[1..raw.len() - 1].contains('"')
        }
    }
}

fn insertion_point(line: &str, end: usize, cursor: usize) -> usize {
    if end < cursor
        && line[end..cursor].chars().all(char::is_whitespace)
        && (line[cursor..].is_empty() || line[cursor..].starts_with(char::is_whitespace))
    {
        cursor
    } else {
        end
    }
}

fn positional(context: &str, create: bool) -> Option<(&'static str, &'static str)> {
    Some(match context {
        "git switch" if create => ("起点", "git.refs"),
        "git switch" | "git checkout" => ("目标分支", "git.branches"),
        "git show" | "git log" | "git diff" | "git rebase" => ("分支或引用", "git.refs"),
        "conda activate" => ("目标环境", "conda.environments"),
        "conda remove" | "conda update" | "conda list" => ("环境中的包", "conda.packages"),
        "pip uninstall" | "pip show" => ("Python 软件包", "python.dependencies"),
        "npm run" | "npm run-script" => ("项目脚本", "npm.scripts"),
        "pnpm run" => ("项目脚本", "pnpm.scripts"),
        "yarn run" => ("项目脚本", "yarn.scripts"),
        "bun run" => ("项目脚本", "bun.scripts"),
        "docker compose up"
        | "docker compose logs"
        | "docker compose exec"
        | "docker compose restart"
        | "docker compose stop" => ("服务", "docker.compose.service"),
        "docker run" => ("镜像", ""),
        _ => return None,
    })
}

fn binding(label: &str, raw: &str, start: usize, index: usize) -> ArgumentBinding {
    ArgumentBinding {
        description_key: None,
        label: label.into(),
        raw: raw.into(),
        quote: analyze_quotes(raw).0.map(char::from),
        option: String::new(),
        value: decode_power_shell(raw),
        description: String::new(),
        span: Replacement {
            start,
            end: start + raw.len(),
        },
        kind: "text".into(),
        editable: literal(raw),
        missing: raw.is_empty(),
        choices: vec![],
        provider: String::new(),
        arg_index: index,
        conflicts: vec![],
        requires: vec![],
        repeatable: true,
    }
}
fn option_label<'a>(context: &str, key: &'a str, provider: &str) -> &'a str {
    match (context, key, provider) {
        ("git switch", "-c" | "--create" | "-C" | "--force-create", _) => "新分支名称",
        ("git", "-C", _) => "仓库目录",
        ("docker run", "--name", _) => "容器名称",
        ("docker run", "--detach" | "-d", _) => "后台运行",
        ("docker run", "--rm", _) => "退出后自动删除",
        ("docker compose", "-f" | "--file", _) => "Compose 配置文件",
        (_, _, "conda.environments") => "目标环境",
        (_, _, "python.modules") => "Python 模块",
        ("conda create" | "conda env create", "-n" | "--name", _) => "新环境名称",
        (_, _, "cargo.packages") => "工作区包",
        (_, _, "cargo.features") => "特性名称",
        (_, _, "cargo.tests") => "测试目标",
        (_, _, "cargo.bins") => "可执行目标",
        (_, _, "cargo.examples") => "示例名称",
        _ => key,
    }
}
fn option<'a>(node: &'a Node, token: &str, ps: bool) -> Option<(&'a OptionDef, usize)> {
    if let Some(opt) = node
        .options
        .iter()
        .filter(|o| o.matches_name(token, ps))
        .max_by_key(|o| o.provider.is_some())
    {
        return Some((opt, 0));
    }
    node.options
        .iter()
        .filter_map(|o| {
            let tail = o.matches_inline(token, ps)?;
            let offset = token.len() - tail.len();
            if offset == 2 && !o.names.iter().any(|s| s.len() == 2) {
                return None;
            }
            Some((o.as_ref(), offset))
        })
        .max_by_key(|(o, offset)| (*offset, o.provider.is_some()))
}
impl CommandModel {
    pub(crate) fn display_description(&self, english: bool) -> &str {
        if english
            && self.builtin
            && let Some(s) = crate::locale::builtin_description(&self.context, &self.description)
        {
            return s;
        }
        &self.description
    }
    pub fn parse(line: &str, cursor: usize, catalog: &Catalog) -> Option<Self> {
        Self::parse_for(line, cursor, catalog, Shell::Pwsh)
    }
    pub fn parse_for(line: &str, cursor: usize, catalog: &Catalog, shell: Shell) -> Option<Self> {
        if !line.is_char_boundary(cursor) || line.len() > 32768 || line.contains(['\r', '\n']) {
            return None;
        }
        let dialect = dialect(shell);
        let tokens = match dialect {
            Some(d) => segment_tokens(line, cursor, d)?,
            None if shell.powershell() => lex_line(line),
            _ => return None,
        };
        let decode = |s: &str| match dialect {
            Some(d) => unix_line::decode(s, d).map_or_else(|| s.to_owned(), |d| d.0),
            None => decode_power_shell(s),
        };
        let binding = |label: &str, raw: &str, start: usize, index: usize| {
            let mut field = binding(label, raw, start, index);
            if let Some(d) = dialect {
                field.quote = raw.chars().next().filter(|c| matches!(c, '\'' | '"'));
                field.editable = false;
                if let Some((value, literal)) = unix_line::decode(raw, d) {
                    field.value = value;
                    field.editable = literal;
                }
            }
            field
        };
        // Do not cross subexpressions, redirections, splats, or comments.
        let comment = tokens
            .iter()
            .position(|t| t.raw.starts_with('#'))
            .unwrap_or(tokens.len());
        if tokens.get(comment).is_some_and(|t| t.start <= cursor) {
            return None;
        }
        let tokens = &tokens[..comment];
        if tokens
            .iter()
            .any(|t| t.separator && !matches!(t.raw.as_str(), "|" | ";" | "&&" | "||"))
        {
            return None;
        }
        let first = tokens
            .iter()
            .rposition(|t| t.separator && t.end <= cursor)
            .map_or(0, |i| i + 1);
        let rest = tokens.get(first..)?;
        let words = &rest[..rest.iter().position(|t| t.separator).unwrap_or(rest.len())];
        let root = words.first()?;
        if !literal(&root.raw) || cursor < root.start || words.len() > 512 {
            return None;
        }
        let command = catalog.shell_root(&decode(&root.raw), dialect.is_some())?;
        let mut node = catalog.nodes.get(&command)?;
        let ps = shell.powershell() && root_is_insensitive(&command);
        let mut model = Self {
            builtin: false,
            original: line.into(),
            cursor,
            context: command.clone(),
            command,
            segment: Replacement {
                start: root.start,
                end: words.last()?.end,
            },
            description: String::new(),
            examples: vec![],
            arguments: words[1..].iter().map(|t| decode(&t.raw)).collect(),
            fields: vec![],
        };
        let module = catalog
            .python_module(&model.command, &model.arguments)
            .map(|(rest, target)| (words.len() - rest.len(), target.to_owned()));
        let (mut i, mut positions, mut end_options, mut uncertain, mut create) =
            (1, 0, false, false, false);
        while i < words.len() {
            let token = &words[i];
            let raw = &token.raw;
            if raw == "--" || raw == "--%" {
                break;
            }
            let child = format!("{} {}", node.path, raw);
            if !end_options
                && positions == 0
                && !uncertain
                && node.children.contains(&child)
                && let Some(next) = catalog.nodes.get(&child)
            {
                node = next;
                i += 1;
                continue;
            }
            if !end_options && raw.starts_with('-') && raw != "-" {
                let def = option(node, raw, ps).or_else(|| {
                    if node.path == "docker run" && raw == "--publish" {
                        option(node, "-p", false)
                    } else {
                        None
                    }
                });
                if let Some((def, offset)) = def {
                    let name = if offset > 0 {
                        raw[..offset].trim_end_matches(['=', ':'])
                    } else {
                        raw.as_str()
                    };
                    create |= node.path == "git switch"
                        && matches!(name, "-c" | "--create" | "-C" | "--force-create");
                    let takes = def.value != ValueKind::None;
                    let separate = takes
                        && offset == 0
                        && !def.optional_value
                        && words
                            .get(i + 1)
                            .is_some_and(|v| !v.raw.starts_with('-') || v.raw == "-");
                    let (value, start) = if !takes || (def.optional_value && offset == 0) {
                        (raw.as_str(), token.start)
                    } else if offset > 0 {
                        (&raw[offset..], token.start + offset)
                    } else if separate {
                        (words[i + 1].raw.as_str(), words[i + 1].start)
                    } else {
                        ("", insertion_point(line, token.end, cursor))
                    };
                    let source = def.provider.as_deref().unwrap_or_default();
                    let mut f =
                        binding(option_label(&node.path, name, source), value, start, i - 1);
                    f.option = name.into();
                    f.description = def.description.clone();
                    if def.source == "builtin" {
                        f.description_key = Some(format!("{} {}", node.path, def.name()));
                    }
                    f.provider = source.into();
                    f.conflicts = def.conflicts.clone();
                    f.requires = def.requires.clone();
                    f.repeatable = def.repeatable;
                    f.choices = def.values.iter().map(|v| v.name.clone()).collect();
                    if !takes || (def.optional_value && offset == 0) {
                        f.kind = "switch".into();
                        f.value = "开启".into();
                        f.choices = vec!["开启".into(), "关闭".into()];
                    } else if def.value.is_directory() {
                        f.kind = "directory".into()
                    } else if def.value.is_path() {
                        f.kind = "file".into()
                    }
                    if node.path == "docker run"
                        && matches!(name, "-p" | "--publish")
                        && !value.is_empty()
                    {
                        model.ports(f, value);
                    } else {
                        model.fields.push(f)
                    }
                    i += 1 + usize::from(separate);
                    if let Some((start, target)) = &module
                        && i == *start
                    {
                        node = catalog.nodes.get(target)?;
                        uncertain = false;
                    }
                    continue;
                }
                let mut f = binding("未知选项", raw, token.start, i - 1);
                f.kind = "unknown".into();
                f.editable = false;
                if raw.starts_with("--") && !raw.contains('=') {
                    f.choices = node
                        .options
                        .iter()
                        .flat_map(|o| &o.names)
                        .filter(|s| s.starts_with(raw.as_str()))
                        .cloned()
                        .collect();
                    f.choices.sort();
                    f.choices.dedup();
                    if !f.choices.is_empty() {
                        f.kind = "option".into();
                        f.editable = true;
                        f.label = "补全选项".into()
                    }
                }
                uncertain = true;
                model.fields.push(f);
                i += 1;
                continue;
            }
            let (label, source) = positional(&node.path, create).unwrap_or((
                "位置参数",
                node.provider
                    .as_deref()
                    .filter(|s| s.starts_with("local."))
                    .unwrap_or_default(),
            ));
            let mut f = binding(label, raw, token.start, i - 1);
            f.editable &= !uncertain;
            f.provider = source.into();
            if node.positional.is_path() {
                f.kind = if node.positional.is_directory() {
                    "directory"
                } else {
                    "file"
                }
                .into()
            }
            if !source.is_empty() {
                f.kind = "text".into()
            }
            if matches!(
                node.path.as_str(),
                "docker run" | "docker compose exec" | "npm run" | "pnpm run"
            ) {
                end_options = true;
                if positions > 0 {
                    f.editable = false;
                    f.label = "传递给程序".into();
                    f.provider.clear()
                }
            }
            if raw.starts_with('@') {
                uncertain = true;
            }
            model.fields.push(f);
            i += 1;
            positions += 1;
        }
        model.context = node.path.clone();
        model.builtin = node.source == "builtin";
        model.description = node.description.clone();
        model.examples = node.examples.clone();
        // A value can have completions without being mandatory. Only use
        // parsed option names here, never a flag-shaped input value.
        let has_option = |names: &[&str]| {
            model
                .fields
                .iter()
                .any(|f| names.contains(&f.option.as_str()))
        };
        let needs_position = match node.path.as_str() {
            "git diff" | "git log" | "git rebase" | "conda list" | "conda activate" => false,
            "conda update" => !has_option(&["--all", "-a"]),
            "conda remove" => !has_option(&["--all"]),
            "pip uninstall" => !has_option(&["--requirement", "-r"]),
            _ => true,
        };
        if positions == 0
            && !uncertain
            && !create
            && needs_position
            && i == words.len()
            && let Some((label, source)) = positional(&node.path, false).or_else(|| {
                node.provider
                    .as_deref()
                    .filter(|s| s.starts_with("local."))
                    .map(|s| ("位置参数", s))
            })
        {
            let mut field = binding(
                label,
                "",
                insertion_point(line, model.segment.end, cursor),
                words.len() - 1,
            );
            field.provider = source.into();
            model.fields.push(field);
        }
        if model.context == "docker run"
            && !uncertain
            && let Some(image) = model.fields.iter().find(|f| f.label == "镜像").cloned()
        {
            for (name, label) in [("-d", "后台运行"), ("--rm", "退出后自动删除")] {
                if !model.fields.iter().any(|f| f.label == label) {
                    let mut field = binding(label, "", image.span.start, image.arg_index);
                    field.kind = "switch".into();
                    field.missing = false;
                    field.option = name.into();
                    field.value = "关闭".into();
                    field.choices = vec!["关闭".into(), "开启".into()];
                    model.fields.push(field);
                }
            }
        }
        Some(model)
    }
    fn ports(&mut self, mut f: ArgumentBinding, raw: &str) {
        let bare = raw
            .strip_suffix("/tcp")
            .or_else(|| raw.strip_suffix("/udp"))
            .unwrap_or(raw);
        let mut parts = bare.rsplitn(3, ':');
        let container = parts.next().unwrap_or_default();
        let host = parts.next();
        if container.parse::<u16>().is_err() || host.is_some_and(|h| h.parse::<u16>().is_err()) {
            f.label = "端口映射".into();
            f.editable = false;
            self.fields.push(f);
            return;
        }
        let split = bare.len() - container.len();
        if let Some(h) = host {
            let mut port = f.clone();
            port.label = "主机端口".into();
            port.kind = "port".into();
            port.span.end = f.span.start + split - 1;
            port.span.start = port.span.end - h.len();
            port.value = h.into();
            port.raw = h.into();
            self.fields.push(port);
        }
        f.label = "容器端口".into();
        f.kind = "port".into();
        f.span.start += split;
        f.span.end = f.span.start + container.len();
        f.value = container.into();
        f.raw = container.into();
        if host.is_none() {
            f.description = "仅指定容器端口，主机端口由 Docker 分配".into()
        }
        self.fields.push(f);
    }
    pub fn edit(&self, index: usize, value: &str, mode: ArgumentMode) -> Result<TextEdit> {
        let f = self
            .fields
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("字段不存在"))?;
        ensure!(f.editable, "表达式只能查看");
        ensure!(
            !value.trim().is_empty() && !value.chars().any(char::is_control),
            "请输入有效的参数值"
        );
        let range = f.span;
        // Only the two synthetic switch choices have translated spellings.
        // Literal user values (including "On", "Off" and "关闭") stay untouched.
        let value = match (f.kind.as_str(), value) {
            ("switch", "On") => "开启",
            ("switch", "Off") => "关闭",
            _ => value,
        };
        let raw = &self.original[range.start..range.end];
        let text = if f.value == value {
            raw.into()
        } else if f.kind == "switch" || f.kind == "option" {
            ensure!(f.choices.iter().any(|v| v == value), "请选择列表中的值");
            if f.kind == "option" {
                value.into()
            } else if value == "开启" {
                let before = if self.original[..range.start].ends_with(char::is_whitespace) {
                    ""
                } else {
                    " "
                };
                let after = if self.original[range.end..].is_empty()
                    || self.original[range.end..].starts_with(char::is_whitespace)
                {
                    ""
                } else {
                    " "
                };
                format!("{before}{}{after}", f.option)
            } else {
                String::new()
            }
        } else {
            ensure!(
                !value.starts_with('-') || f.kind == "port",
                "不能将选项作为参数值"
            );
            if f.kind == "port" {
                ensure!(
                    value.parse::<u16>().is_ok_and(|n| n > 0)
                        && value.bytes().all(|b| b.is_ascii_digit()),
                    "端口范围为 1–65535"
                );
            }
            if matches!(f.label.as_str(), "目标分支" | "新分支名称") {
                blueberry_guide::validate("guided:branch", "branch", value)
                    .map_err(anyhow::Error::msg)?;
            }
            let mut text = invocation::literal(value, mode);
            if raw.starts_with('\'') && !text.starts_with('\'') {
                text = format!("'{text}'")
            }
            if raw.starts_with('"')
                && !value.contains(['"', '$', '\x60'])
                && mode != ArgumentMode::NativeLegacy
                && (!matches!(mode, ArgumentMode::Posix | ArgumentMode::Fish)
                    || !value.contains(['\\', '!']))
            {
                text = format!("\"{value}\"");
            }
            if f.missing
                && !self.original[..range.start].ends_with([':', '='])
                && !self.original[..range.start].ends_with(char::is_whitespace)
            {
                text.insert(0, ' ')
            }
            text
        };
        Ok(TextEdit { range, text })
    }
    pub fn preview(&self, index: usize, value: &str, mode: ArgumentMode) -> Result<String> {
        self.edit(index, value, mode)?.apply(&self.original)
    }
    pub(crate) fn provider_context(&self, f: &ArgumentBinding) -> InputContext {
        let mut arguments = self.arguments[..f.arg_index.min(self.arguments.len())].to_vec();
        if !f.option.is_empty() {
            arguments.push(f.option.clone())
        }
        InputContext {
            command: self.command.clone(),
            arguments,
            ..Default::default()
        }
    }
    pub(crate) fn field_candidates(&self, english: bool) -> Vec<Candidate> {
        self.fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let label = if english {
                    crate::locale::term(&f.label)
                } else {
                    &f.label
                };
                let value = if f.missing {
                    if english { "Required" } else { "待填写" }
                } else {
                    f.display_value(&f.value, english)
                };
                Candidate {
                    id: format!("editor:field:{i}"),
                    label: format!("{label}  {value}"),
                    description: f.display_description(english).into(),
                    detail: format!("{}\n{}", self.context, self.original),
                    source: "命令编辑器".into(),
                    ..Default::default()
                }
            })
            .collect()
    }
    pub(crate) fn parameter(f: &ArgumentBinding) -> TemplateParameter {
        TemplateParameter {
            name: "value".into(),
            label: f.label.clone(),
            kind: if matches!(f.kind.as_str(), "option" | "switch") {
                "enum"
            } else if matches!(f.kind.as_str(), "file" | "directory") {
                &f.kind
            } else {
                "text"
            }
            .into(),
            required: true,
            values: f.choices.clone(),
            source: f.provider.clone(),
            ..Default::default()
        }
    }
    pub(crate) fn line(&self) -> &str {
        &self.original
    }
}
