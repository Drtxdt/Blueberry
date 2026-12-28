pub(crate) mod intent;
mod presentation;
use crate::{
    config,
    model::{Candidate, CandidateKind},
};
use anyhow::{Context, Result, bail};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers, MouseEventKind};
pub(crate) use presentation::GuideView;
use serde::{Deserialize, Serialize};
#[cfg(any(windows, test))]
use std::time::Duration;
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    io::{self, IsTerminal, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    sync::{Arc, Mutex, OnceLock, RwLock},
    thread,
};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum HubKind {
    #[default]
    Favorite,
    Template,
    Action,
    History,
    Project,
    Guided,
}
#[derive(Clone, Default, Deserialize, Serialize)]
struct SavedCommand {
    name: String,
    command: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(skip)]
    kind: HubKind,
    #[serde(skip)]
    template: Option<CommandTemplate>,
}
#[derive(Clone, Default, Deserialize, Serialize)]
struct Commands {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    favorites: Vec<SavedCommand>,
    #[serde(default)]
    templates: Vec<CommandTemplate>,
}
#[derive(Default)]
struct CommandsCacheState {
    commands: Commands,
    error: Option<String>,
    ready: bool,
}
struct CommandsCache {
    state: RwLock<CommandsCacheState>,
    wake: std::sync::mpsc::SyncSender<()>,
    listener: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}
static COMMANDS_CACHE: OnceLock<Arc<CommandsCache>> = OnceLock::new();
fn commands_cache() -> &'static Arc<CommandsCache> {
    COMMANDS_CACHE.get_or_init(|| {
        let (mut changes, wake) = crate::reload::FileChanges::new();
        let cache = Arc::new(CommandsCache {
            state: RwLock::new(CommandsCacheState::default()),
            wake,
            listener: Mutex::new(None),
        });
        let worker = cache.clone();
        thread::spawn(move || {
            let mut previous: Option<std::result::Result<Option<String>, String>> = None;
            loop {
                let path = config::commands_path();
                changes.arm(std::slice::from_ref(&path));
                let current = read_commands_text(&path).map_err(|error| format!("{error:#}"));
                if previous.as_ref() != Some(&current) {
                    let loaded = match &current {
                        Ok(Some(text)) => parse_commands(&path, text),
                        Ok(None) => Ok(Commands::default()),
                        Err(error) => Err(anyhow::anyhow!("{error}")),
                    };
                    {
                        let mut state = worker.state.write().unwrap();
                        state.ready = true;
                        match loaded {
                            Ok(commands) => {
                                state.commands = commands;
                                state.error = None;
                            }
                            Err(error) => state.error = Some(format!("{error:#}")),
                        }
                    }
                    if let Some(listener) = worker.listener.lock().unwrap().as_ref() {
                        listener();
                    }
                    previous = Some(current);
                }
                changes.wait();
            }
        });
        cache
    })
}
pub fn warm_commands_cache() {
    let _ = commands_cache();
}
pub fn refresh_commands_cache() {
    let _ = commands_cache().wake.try_send(());
}
pub fn on_commands_change(listener: impl Fn() + Send + Sync + 'static) {
    let cache = commands_cache();
    *cache.listener.lock().unwrap() = Some(Box::new(listener));
    if cache.state.read().unwrap().ready
        && let Some(listener) = cache.listener.lock().unwrap().as_ref()
    {
        listener();
    }
}
pub fn commands_status() -> (bool, Option<String>) {
    let state = commands_cache().state.read().unwrap();
    (state.ready, state.error.clone())
}
pub fn inspect_commands() -> Result<usize> {
    let commands = load_commands(&config::commands_path())?;
    Ok(commands.favorites.len() + commands.templates.len())
}
fn cached_commands() -> Commands {
    commands_cache().state.read().unwrap().commands.clone()
}

fn read_commands_text(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("无法读取 {}", path.display())),
    }
}
fn parse_commands(path: &Path, text: &str) -> Result<Commands> {
    let commands: Commands =
        toml::from_str(text).with_context(|| format!("无法解析 {}", path.display()))?;
    if commands.schema_version > 2 {
        bail!(
            "{} 使用不支持的 schema_version {}",
            path.display(),
            commands.schema_version
        );
    }
    Ok(commands)
}
fn load_commands(path: &Path) -> Result<Commands> {
    read_commands_text(path)?
        .map(|text| parse_commands(path, &text))
        .unwrap_or_else(|| Ok(Commands::default()))
}

#[derive(Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct CommandTemplate {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub tokens: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub parameters: Vec<TemplateParameter>,
}
#[derive(Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct TemplateParameter {
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "text_kind")]
    pub kind: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: String,
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub source: String,
    /// Option emitted together with a nonempty value, never on its own.
    #[serde(default)]
    pub flag: String,
}
fn text_kind() -> String {
    "text".into()
}

impl CommandTemplate {
    fn preview(&self) -> String {
        if self.tokens.is_empty() {
            self.command.clone()
        } else {
            self.tokens.join(" ")
        }
    }
    pub fn render(&self, values: &BTreeMap<String, String>) -> Result<String> {
        self.render_with_mode(values, crate::invocation::ArgumentMode::PowerShell)
    }
    pub fn render_with_mode(
        &self,
        values: &BTreeMap<String, String>,
        mode: crate::invocation::ArgumentMode,
    ) -> Result<String> {
        use crate::invocation::{Invocation, Word};
        if self.tokens.is_empty() {
            return Ok(fill_placeholders_with_mode(&self.command, values, mode));
        }
        let mut output = Vec::new();
        for token in &self.tokens {
            if let Some(name) = token.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                let Some(parameter) = self.parameters.iter().find(|p| p.name == name) else {
                    anyhow::bail!("模板字段 {name} 没有参数定义")
                };
                let value = values
                    .get(name)
                    .filter(|v| !v.is_empty())
                    .unwrap_or(&parameter.default);
                blueberry_guide::validate(&self.id, name, value).map_err(anyhow::Error::msg)?;
                if parameter.required && value.is_empty() {
                    anyhow::bail!(
                        "参数 {} 不能为空",
                        if parameter.label.is_empty() {
                            name
                        } else {
                            &parameter.label
                        }
                    )
                }
                if parameter.kind == "enum"
                    && !value.is_empty()
                    && !parameter.values.iter().any(|v| v == value)
                {
                    anyhow::bail!("参数 {name} 不在枚举值中")
                }
                if value.is_empty() {
                    continue;
                }
                if !parameter.flag.is_empty() {
                    anyhow::ensure!(
                        parameter.flag.starts_with('-')
                            && parameter
                                .flag
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || c == '-'),
                        "模板参数的选项格式无效"
                    );
                    output.push(Word::Syntax(parameter.flag.clone()));
                }
                output.push(Word::Literal(value.clone()));
            } else if token.contains('{') || token.contains('}') {
                anyhow::bail!("模板占位符必须独占一个参数")
            } else {
                output.push(Word::Syntax(token.clone()))
            }
        }
        Ok(Invocation { words: output }.render(mode))
    }
}
#[derive(Clone)]
pub struct TemplateForm {
    template: CommandTemplate,
    fields: Vec<TemplateParameter>,
    index: usize,
    values: BTreeMap<String, String>,
    pub(crate) argument_mode: crate::invocation::ArgumentMode,
    pub(crate) edit_context: Option<crate::model::InputContext>,
}
impl TemplateForm {
    pub fn new(template: CommandTemplate) -> Result<Self> {
        let names = if template.tokens.is_empty() {
            placeholder_names(&template.command)
        } else {
            template
                .tokens
                .iter()
                .filter_map(|token| token.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let mut fields = Vec::new();
        for name in names {
            if fields
                .iter()
                .any(|field: &TemplateParameter| field.name == name)
            {
                continue;
            }
            let mut field = template
                .parameters
                .iter()
                .find(|field| field.name == name)
                .cloned()
                .or_else(|| {
                    template.tokens.is_empty().then(|| TemplateParameter {
                        name: name.clone(),
                        required: true,
                        ..Default::default()
                    })
                })
                .with_context(|| format!("模板字段 {name} 没有参数定义"))?;
            if field.kind.is_empty() {
                field.kind = text_kind();
            }
            if !matches!(
                field.kind.as_str(),
                "text" | "file" | "directory" | "enum" | "dynamic"
            ) {
                bail!("参数 {} 使用未知类型 {}", field.name, field.kind);
            }
            fields.push(field);
        }
        Ok(Self {
            template,
            fields,
            index: 0,
            values: BTreeMap::new(),
            argument_mode: Default::default(),
            edit_context: None,
        })
    }
    pub fn with_shell(
        mut self,
        environment: &BTreeMap<String, String>,
        commands: &[crate::model::ShellCommand],
        cwd: &Path,
    ) -> Self {
        self.argument_mode = crate::invocation::shell_mode(
            &self.provider_context().command,
            environment,
            commands,
            cwd,
        );
        self
    }
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }
    pub fn position(&self) -> (usize, usize) {
        (self.index + 1, self.fields.len())
    }
    pub fn current(&self) -> Option<&TemplateParameter> {
        self.fields.get(self.index)
    }
    pub fn current_value(&self) -> &str {
        self.current()
            .and_then(|field| self.values.get(&field.name))
            .map(String::as_str)
            .unwrap_or("")
    }
    pub fn back(&mut self) -> bool {
        if self.index == 0 {
            return false;
        }
        self.index -= 1;
        for field in self.fields.iter_mut().skip(self.index + 1) {
            self.values.remove(&field.name);
            if !field.source.is_empty() || matches!(field.kind.as_str(), "file" | "directory") {
                field.values.clear();
            }
        }
        true
    }
    /// Build provider input from the form, never the unrelated editor buffer.
    pub fn provider_context(&self) -> crate::model::InputContext {
        if let Some(context) = &self.edit_context {
            return context.clone();
        }
        if !self.template.tokens.is_empty() {
            let mut words = Vec::new();
            for token in &self.template.tokens {
                if let Some(name) = token.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                    if self.current().is_some_and(|field| field.name == name) {
                        break;
                    }
                    let value = self.values.get(name).cloned().or_else(|| {
                        self.fields
                            .iter()
                            .find(|field| field.name == name)
                            .map(|field| field.default.clone())
                    });
                    if let Some(value) = value.filter(|value| !value.is_empty()) {
                        if let Some(field) = self.fields.iter().find(|field| field.name == name)
                            && !field.flag.is_empty()
                        {
                            words.push(field.flag.clone());
                        }
                        words.push(value);
                    }
                } else {
                    words.push(token.clone());
                }
            }
            return crate::model::InputContext {
                command: words.first().cloned().unwrap_or_default(),
                arguments: words.into_iter().skip(1).collect(),
                ..Default::default()
            };
        }
        let command = &self.template.command;
        let end = self
            .current()
            .and_then(|field| {
                [format!("{{{}}}", field.name), format!("<{}>", field.name)]
                    .iter()
                    .filter_map(|marker| command.find(marker))
                    .min()
            })
            .unwrap_or(command.len());
        let line = format!("{} ", fill_placeholders(&command[..end], &self.values));
        crate::engine::CommandIndex::default().input_context(&line, line.len())
    }
    pub fn set_values(&mut self, name: &str, values: Vec<String>) {
        if let Some(field) = self.fields.iter_mut().find(|field| field.name == name) {
            field.values = values;
        }
    }
    pub fn preview(&self) -> String {
        self.preview_values(&self.values, false)
    }

    // Only the highlighted row is previewed. The uncommitted field is never
    // written into the form, even on a late provider refresh.
    pub(crate) fn preview_value(&self, text: &str) -> String {
        let Some(field) = self.current() else {
            return self.preview();
        };
        let mut values = self.values.clone();
        let value = if text.is_empty() {
            &field.default
        } else {
            text
        };
        if value.is_empty() && field.required {
            values.remove(&field.name);
        } else {
            values.insert(field.name.clone(), value.to_owned());
        }
        self.preview_values(&values, true)
    }

    fn preview_values(&self, values: &BTreeMap<String, String>, interactive: bool) -> String {
        if self.template.tokens.is_empty() {
            return fill_placeholders_with_mode(
                &self.template.preview(),
                values,
                self.argument_mode,
            );
        }
        let mut words = Vec::new();
        for token in &self.template.tokens {
            if let Some(name) = token.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                let Some(field) = self.fields.iter().find(|field| field.name == name) else {
                    continue;
                };
                if values.get(name).is_some_and(|v| v.is_empty())
                    || (interactive && !field.required && !values.contains_key(name))
                {
                    continue;
                }
                if !field.flag.is_empty() {
                    words.push(field.flag.clone());
                }
                words.push(
                    values
                        .get(name)
                        .map(|value| crate::invocation::literal(value, self.argument_mode))
                        .unwrap_or_else(|| {
                            if interactive {
                                format!("‹{}›", field.label_or_name())
                            } else {
                                token.clone()
                            }
                        }),
                );
            } else {
                words.push(token.clone());
            }
        }
        words.join(" ")
    }
    pub fn submit(&mut self, entered: &str) -> Result<bool> {
        let field = self.current().context("参数表单已经结束")?;
        let value = if entered.is_empty() {
            field.default.as_str()
        } else {
            entered
        };
        blueberry_guide::validate(&self.template.id, &field.name, value)
            .map_err(anyhow::Error::msg)?;
        if field.required && value.is_empty() {
            bail!("参数 {} 不能为空", field.label_or_name());
        }
        if field.kind == "enum" && !value.is_empty() && !field.values.iter().any(|v| v == value) {
            bail!("参数 {} 不在可选值中", field.label_or_name());
        }
        self.values.insert(field.name.clone(), value.to_owned());
        self.index += 1;
        Ok(self.index == self.fields.len())
    }
    pub fn finish(&self) -> Result<String> {
        if self.index != self.fields.len() {
            bail!("参数尚未填写完毕");
        }
        self.template
            .render_with_mode(&self.values, self.argument_mode)
    }

    /// Commit a field transition only after validation and, on the final
    /// field, command rendering and project approval have all succeeded.
    /// Both hosts retain the editable field on any recoverable failure.
    pub fn advance(&mut self, entered: &str, project: bool, cwd: &Path) -> Result<Option<String>> {
        let mut next = self.clone();
        let command = if next.submit(entered)? {
            if project {
                crate::packs::verify_approval(cwd)?;
            }
            Some(next.finish()?)
        } else {
            None
        };
        *self = next;
        Ok(command)
    }
}

/// Field items are individual rows. A free-form edit, default or skip is
/// kept distinct from suggestions, so filtering cannot silently change it.
pub fn form_completion(
    form: &TemplateForm,
    entered: &str,
    original_len: usize,
) -> crate::model::Completion {
    form_completion_for(form, entered, original_len, false)
}

pub(crate) fn form_completion_for(
    form: &TemplateForm,
    entered: &str,
    original_len: usize,
    english: bool,
) -> crate::model::Completion {
    let Some(field) = form.current() else {
        return Default::default();
    };
    let name = field.label_or_name();
    let (position, count) = form.position();
    let mut candidates = Vec::new();
    let exact = !entered.is_empty() && field.values.iter().any(|v| v == entered);
    let query = entered.to_lowercase();
    let mut seen = HashSet::new();
    let mut later = Vec::new();
    for value in &field.values {
        if value.is_empty()
            || (entered.is_empty() && value == &field.default)
            || !seen.insert(value)
        {
            continue;
        }
        let preferred = if entered.is_empty() {
            true
        } else if exact {
            value == entered
        } else {
            let lower = value.to_lowercase();
            if !lower.contains(&query) {
                continue;
            }
            lower.starts_with(&query)
        };
        let row = Candidate {
            label: value.clone(),
            insert_text: value.clone(),
            id: form.value_id(value),
            kind: match field.kind.as_str() {
                "directory" => CandidateKind::Directory,
                "file" => CandidateKind::File,
                _ => CandidateKind::Value,
            },
            source: field.source_name().into(),
            ..Default::default()
        };
        if preferred {
            candidates.push(row);
        } else {
            later.push(row);
        }
    }
    candidates.extend(later);
    // For enums the first filtered choice is valid. Text fields always
    // preserve the literal edit, even if it is a prefix of a longer value.
    let editable = candidates.is_empty()
        || if entered.is_empty() {
            !field.required || !field.default.is_empty()
        } else {
            !exact && field.kind != "enum"
        };
    if editable {
        let (label, description) = if !entered.is_empty() {
            let hint = if candidates.is_empty() && !field.values.is_empty() {
                if field.kind == "enum" {
                    "没有匹配项，请修改筛选"
                } else {
                    "没有匹配项，使用输入值"
                }
            } else {
                "手动输入"
            };
            (entered.to_owned(), hint)
        } else if !field.default.is_empty() {
            (
                if english {
                    format!("Default: {}", field.default)
                } else {
                    format!("默认值：{}", field.default)
                },
                "直接确认使用默认值",
            )
        } else if !field.required {
            (
                if english {
                    "Skip this field"
                } else {
                    "跳过此项"
                }
                .into(),
                "留空继续",
            )
        } else {
            (
                if english {
                    format!("Enter {name}")
                } else {
                    format!("输入{name}")
                },
                "等待输入",
            )
        };
        candidates.insert(
            0,
            Candidate {
                label,
                description: description.into(),
                insert_text: if entered.is_empty() {
                    field.default.clone()
                } else {
                    entered.to_owned()
                },
                id: format!("hub-input:{}:{}", form.index, field.name),
                source: "手动输入".into(),
                ..Default::default()
            },
        );
    }
    let status = if field.required { "必填" } else { "可选" };
    let label = name.strip_suffix("（可选）").unwrap_or(name);
    let mut heading = if english {
        format!(
            "Argument: {label} · {position}/{count} · {}",
            crate::locale::term(status)
        )
    } else {
        format!("填写参数：{label} · 参数 {position}/{count} · {status}")
    };
    if !field.flag.is_empty() {
        heading.push_str(&format!(" · {}", field.flag));
    }
    crate::model::Completion {
        replace_end: original_len,
        candidates,
        argument_hint: heading,
        ..Default::default()
    }
}

impl TemplateForm {
    pub(crate) fn value_id(&self, value: &str) -> String {
        format!("hub-value:{}:{}:{value}", self.template.id, self.index)
    }
}

impl TemplateParameter {
    pub(crate) fn needs_values(&self) -> bool {
        matches!(self.kind.as_str(), "file" | "directory") || !self.source.is_empty()
    }

    fn source_name(&self) -> &'static str {
        match self.source.as_str() {
            "git.branches" => "Git 分支",
            "git.refs" => "Git 引用",
            "git.worktrees" => "Git 工作树",
            "cargo.packages" => "工作区包",
            "cargo.features" => "Cargo 特性",
            "cargo.tests" => "测试目标",
            "cargo.bins" => "可执行目标",
            "cargo.examples" => "Cargo 示例",
            "docker.compose.service" => "Compose 服务",
            "dotnet.projects" => ".NET 项目",
            "conda.environments" => "Conda 环境",
            "ros2.run" | "ros2.launch" if self.name == "package" => "已安装的 ROS 2 包",
            "ros2.run" => "ROS 2 可执行程序",
            "ros2.launch" => "ROS 2 启动文件",
            "ros2.interface" => "ROS 2 接口类型",
            "ssh.hosts" => "主机别名",
            "python.groups" => "Python 依赖组",
            "python.scripts" => "Python 脚本",
            "python.tests" => "Python 测试",
            "npm.scripts" | "pnpm.scripts" | "yarn.scripts" | "bun.scripts" => "项目脚本",
            _ => match self.kind.as_str() {
                "file" => "文件",
                "directory" => "目录",
                "enum" => "可选值",
                _ => "项目候选",
            },
        }
    }

    pub(crate) fn label_or_name(&self) -> &str {
        if self.label.is_empty() {
            &self.name
        } else {
            &self.label
        }
    }
}
pub fn parameter_suggestions(
    field: &TemplateParameter,
    context: &crate::model::InputContext,
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    parameter_suggestions_in(field, context, cwd, environment, None)
}
pub(crate) fn parameter_suggestions_in(
    field: &TemplateParameter,
    context: &crate::model::InputContext,
    cwd: &Path,
    environment: &BTreeMap<String, String>,
    definition: Option<&crate::sdk::Definition>,
) -> Result<Vec<String>, String> {
    let cancelled = AtomicBool::new(false);
    if let Some(def) = definition {
        let query = crate::providers::ProjectQuery {
            cwd: cwd.into(),
            ..Default::default()
        };
        let r = crate::sdk::collect(def, &query, &cancelled);
        if r.incomplete {
            return Err(r.diagnostics.join("、"));
        }
        return Ok(r.candidates.into_iter().map(|c| c.value).collect());
    }
    if matches!(field.kind.as_str(), "file" | "directory") {
        let mut cache = crate::paths::PathCache::default();
        let context = crate::model::InputContext::default();
        let mut values = Vec::new();
        for _ in 0..64 {
            let result = cache.complete(
                "",
                0,
                &context,
                cwd,
                environment,
                field.kind == "directory",
                &cancelled,
            );
            values = result
                .candidates
                .into_iter()
                .map(|candidate| candidate.label)
                .take(100)
                .collect();
            if !result.scan_pending {
                break;
            }
        }
        return Ok(values);
    }
    if field.source.is_empty() {
        return Ok(field.values.clone());
    }
    if context.command.is_empty() {
        return Err("模板未提供命令上下文".into());
    }
    let mut environment = environment.clone();
    environment.remove("BLUEBERRY_REMOTE_REQUESTED");
    let mut query = crate::providers::ProjectQuery::new(
        0,
        &context.command,
        &context.arguments,
        "",
        cwd,
        environment,
    );
    query.provider = Some(field.source.clone());
    let result = crate::providers::collect(&query, &cancelled);
    if !result.diagnostics.is_empty() {
        return Err(result.diagnostics.join("；"));
    }
    Ok(result
        .candidates
        .into_iter()
        .map(|candidate| candidate.value)
        .take(100)
        .collect())
}
pub fn quote_powershell_token(value: &str) -> String {
    crate::invocation::literal(value, crate::invocation::ArgumentMode::PowerShell)
}
pub fn placeholder_names(command: &str) -> Vec<String> {
    let mut names = Vec::new();
    let chars = command.char_indices().collect::<Vec<_>>();
    let mut index = 0;
    while index < chars.len() {
        let (start, ch) = chars[index];
        let close = match ch {
            '{' => '}',
            '<' => '>',
            _ => {
                index += 1;
                continue;
            }
        };
        if let Some((offset, (end, _))) = chars[index + 1..]
            .iter()
            .enumerate()
            .find(|(_, (_, c))| *c == close)
        {
            let name = &command[start + ch.len_utf8()..*end];
            if !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                && !names.iter().any(|n| n == name)
            {
                names.push(name.to_owned())
            }
            index += offset + 2
        } else {
            index += 1
        }
    }
    names
}
pub fn fill_placeholders(command: &str, values: &BTreeMap<String, String>) -> String {
    fill_placeholders_with_mode(command, values, crate::invocation::ArgumentMode::PowerShell)
}
fn fill_placeholders_with_mode(
    command: &str,
    values: &BTreeMap<String, String>,
    mode: crate::invocation::ArgumentMode,
) -> String {
    let mut result = command.to_owned();
    for (name, value) in values {
        let value = crate::invocation::literal(value, mode);
        result = result
            .replace(&format!("{{{name}}}"), &value)
            .replace(&format!("<{name}>"), &value);
    }
    result
}
fn templates_as_commands(values: Vec<CommandTemplate>) -> Vec<SavedCommand> {
    values
        .into_iter()
        .map(|item| {
            let command = item.preview();
            SavedCommand {
                name: item.name.clone(),
                command,
                description: if item.description.is_empty() {
                    "用户模板".into()
                } else {
                    item.description.clone()
                },
                tags: item.tags.clone(),
                kind: HubKind::Template,
                template: Some(item),
            }
        })
        .collect()
}
fn project_templates_as_commands(values: Vec<CommandTemplate>) -> Vec<SavedCommand> {
    templates_as_commands(values)
        .into_iter()
        .map(|mut item| {
            item.kind = HubKind::Project;
            item
        })
        .collect()
}
fn guided_as_command(template: CommandTemplate) -> SavedCommand {
    let mut item = templates_as_commands(vec![template]).remove(0);
    item.kind = HubKind::Guided;
    item
}
pub fn guided_template(line: &str, cursor: usize) -> Option<CommandTemplate> {
    if cursor > line.len() || !line.is_char_boundary(cursor) {
        return None;
    }
    let before = &line[..cursor];
    let after = &line[cursor..];
    if (!after.is_empty() && !after.starts_with(char::is_whitespace))
        || line
            .chars()
            .any(|ch| ch.is_control() || "'\";|&`{}<>".contains(ch))
    {
        return None;
    }
    if after.is_empty()
        && let Some(id) = blueberry_guide::intent(before)
    {
        return workflow_templates()
            .into_iter()
            .find(|entry| entry.id.strip_prefix("builtin:") == Some(id));
    }
    let words = before.split_whitespace().collect::<Vec<_>>();
    let (id, name, parameter, label, kind, source) = match words.as_slice() {
        ["git", "switch"] => (
            "git-switch",
            "继续填写 Git 目标分支",
            "branch",
            "目标分支",
            "dynamic",
            "git.branches",
        ),
        ["git", "show"] => (
            "git-show",
            "继续填写 Git 引用",
            "revision",
            "分支或引用",
            "dynamic",
            "git.refs",
        ),
        ["cargo", "run", "--bin"] => (
            "cargo-bin",
            "继续填写 Cargo 运行目标",
            "bin",
            "可执行目标",
            "dynamic",
            "cargo.bins",
        ),
        ["cargo", "run", "--example"] => (
            "cargo-example",
            "继续填写 Cargo 示例",
            "example",
            "示例名称",
            "dynamic",
            "cargo.examples",
        ),
        ["npm", "run"] => (
            "npm-run",
            "继续填写 npm 脚本",
            "script",
            "项目脚本",
            "dynamic",
            "npm.scripts",
        ),
        ["pnpm", "run"] => (
            "pnpm-run",
            "继续填写 pnpm 脚本",
            "script",
            "项目脚本",
            "dynamic",
            "pnpm.scripts",
        ),
        ["yarn", "run"] => (
            "yarn-run",
            "继续填写 yarn 脚本",
            "script",
            "项目脚本",
            "dynamic",
            "yarn.scripts",
        ),
        ["bun", "run"] => (
            "bun-run",
            "继续填写 bun 脚本",
            "script",
            "项目脚本",
            "dynamic",
            "bun.scripts",
        ),
        ["git", "switch", "-c"] => (
            "git-branch",
            "继续填写 Git 分支",
            "BRANCH",
            "新分支名称",
            "text",
            "",
        ),
        [
            "cargo",
            "test" | "build" | "check" | "run",
            "-p" | "--package",
        ] => (
            "cargo-package",
            "继续填写 Cargo 包",
            "PACKAGE",
            "工作区包",
            "dynamic",
            "cargo.packages",
        ),
        ["cargo", "test" | "build" | "check" | "run", "--features"] => (
            "cargo-features",
            "继续填写 Cargo 特性",
            "FEATURES",
            "特性名称",
            "dynamic",
            "cargo.features",
        ),
        ["cargo", "test", "--test"] => (
            "cargo-test",
            "继续填写 Cargo 测试目标",
            "TARGET",
            "测试目标",
            "dynamic",
            "cargo.tests",
        ),
        ["docker", "compose", "up"] | ["docker", "compose", "up", "-d"] => (
            "compose-up",
            "继续填写 Compose 服务",
            "SERVICE",
            "服务",
            "dynamic",
            "docker.compose.service",
        ),
        ["docker", "compose", "logs"] | ["docker", "compose", "logs", "-f"] => (
            "compose-logs",
            "继续填写 Compose 日志服务",
            "SERVICE",
            "服务",
            "dynamic",
            "docker.compose.service",
        ),
        _ => return None,
    };
    let separator = if before.ends_with(char::is_whitespace) {
        ""
    } else {
        " "
    };
    Some(CommandTemplate {
        id: format!("guided:{id}"),
        name: name.into(),
        command: format!("{before}{separator}{{{parameter}}}{after}"),
        description: "从当前命令继续；确认只填回，不执行".into(),
        parameters: vec![TemplateParameter {
            name: parameter.into(),
            label: label.into(),
            kind: kind.into(),
            source: source.into(),
            required: true,
            ..Default::default()
        }],
        ..Default::default()
    })
}

#[cfg(windows)]
fn publish_commands(temporary: &Path, path: &Path, original: Option<&str>) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::{
        Foundation::GENERIC_READ,
        Storage::FileSystem::{DELETE, FILE_SHARE_DELETE, FILE_SHARE_READ},
    };

    let changed = || io::Error::other("保存期间被外部修改，未覆盖原文件");
    let Some(expected) = original else {
        return match blueberry_core::install_new_file(temporary, path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(changed()),
            result => result,
        };
    };

    // Request DELETE before reading: a reader denying replacement must
    // release its handle before our final validation. Deny in-place writes
    // until the rename has finished, even if a retry is descheduled.
    let mut guard = fs::OpenOptions::new()
        .access_mode(GENERIC_READ | DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)?;
    let mut current = Vec::new();
    guard.read_to_end(&mut current)?;
    if current != expected.as_bytes() {
        return Err(changed());
    }
    store_trace("guarded", Some(expected));
    // A plain MoveFileExW cannot replace the open destination. Rust's
    // Windows rename supports POSIX replacement of a delete-shared file.
    // If unsupported, fail without dropping the guard and retrying unguarded.
    fs::rename(temporary, path)
}

fn edit_commands(path: &Path, edit: impl FnOnce(&mut DocumentMut) -> Result<bool>) -> Result<bool> {
    let parent = path.parent().context("收藏文件没有父目录")?;
    fs::create_dir_all(parent).with_context(|| format!("无法创建 {}", parent.display()))?;
    // The operating system releases this lock when a process exits, including
    // when it is interrupted between the read and the replacement.
    let lock_path = path.with_extension("toml.lock");
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .with_context(|| format!("无法打开锁文件 {}", lock_path.display()))?;
    lock.lock()
        .with_context(|| format!("无法锁定 {}", lock_path.display()))?;
    store_trace("locked", None);
    let original = read_commands_text(path)?;
    store_trace("read", original.as_deref());
    let mut document: DocumentMut = if let Some(text) = original.as_deref() {
        parse_commands(path, text)?;
        text.parse()
            .with_context(|| format!("无法解析 {}", path.display()))?
    } else {
        DocumentMut::new()
    };
    if !edit(&mut document)? {
        return Ok(false);
    }
    document["schema_version"] = value(2);
    let bytes = document.to_string().into_bytes();
    let temporary = parent.join(format!(".commands-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        output.write_all(&bytes)?;
        output.sync_all()?;
        drop(output);
        #[cfg(test)]
        if let Some(marker) = std::env::var_os("BLUEBERRY_TEST_STORE_PAUSE") {
            fs::write(marker, b"synced")?;
            loop {
                thread::park_timeout(Duration::from_millis(100));
            }
        }
        let validate = || -> Result<()> {
            let current = read_commands_text(path)?;
            store_trace("validate", current.as_deref());
            if current != original {
                bail!("{} 在保存期间被外部修改；未覆盖原文件", path.display());
            }
            Ok(())
        };
        #[cfg(windows)]
        {
            let retry_until = std::time::Instant::now() + Duration::from_millis(500);
            loop {
                // Keep our writer lock, checking external edits after each wait.
                validate()?;
                let replacement = publish_commands(&temporary, path, original.as_deref());
                if replacement.as_ref().is_err_and(|error| {
                    matches!(error.raw_os_error(), Some(5 | 32 | 33))
                        && std::time::Instant::now() < retry_until
                }) {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                replacement.with_context(|| format!("无法替换 {}", path.display()))?;
                break;
            }
        }
        #[cfg(not(windows))]
        {
            validate()?;
            crate::engine::replace_file(&temporary, path)
                .with_context(|| format!("无法替换 {}", path.display()))?;
        }
        store_trace("replaced", std::str::from_utf8(&bytes).ok());
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result?;
    store_trace("unlock", None);
    drop(lock);
    refresh_commands_cache();
    Ok(true)
}

fn store_trace(_stage: &str, _contents: Option<&str>) {
    #[cfg(debug_assertions)]
    if std::env::var_os("BLUEBERRY_TEST_STORE_TRACE").is_some() {
        use sha2::{Digest, Sha256};
        eprintln!(
            "store_trace {}",
            serde_json::json!({
                "pid":std::process::id(), "stage":_stage,
                "at_ns":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos(),
                "sha256":_contents.map(|text|format!("{:x}",Sha256::digest(text.as_bytes())))
            })
        );
    }
}

fn favorites_table(document: &mut DocumentMut) -> Result<&mut ArrayOfTables> {
    if document.get("favorites").is_none() {
        document["favorites"] = Item::ArrayOfTables(ArrayOfTables::new());
    }
    document["favorites"]
        .as_array_of_tables_mut()
        .context("favorites 必须是表数组")
}
fn add_favorite_at(path: &Path, name: &str, command: &str) -> Result<()> {
    edit_commands(path, |document| {
        let favorites = favorites_table(document)?;
        if let Some(item) = favorites
            .iter_mut()
            .find(|item| item.get("name").and_then(Item::as_str) == Some(name))
        {
            item["command"] = value(command);
        } else {
            let mut item = Table::new();
            item["name"] = value(name);
            item["command"] = value(command);
            item["description"] = value("用户收藏");
            favorites.push(item);
        }
        Ok(true)
    })?;
    Ok(())
}
fn remove_favorite_at(path: &Path, name: &str) -> Result<usize> {
    let mut removed = 0;
    edit_commands(path, |document| {
        if let Some(favorites) = document.get_mut("favorites") {
            let favorites = favorites
                .as_array_of_tables_mut()
                .context("favorites 必须是表数组")?;
            for index in (0..favorites.len()).rev() {
                if favorites
                    .get(index)
                    .and_then(|item| item.get("name"))
                    .and_then(Item::as_str)
                    == Some(name)
                {
                    favorites.remove(index);
                    removed += 1;
                }
            }
        }
        Ok(removed > 0)
    })?;
    Ok(removed)
}
pub fn add_favorite(name: &str, command: &str) -> Result<()> {
    add_favorite_at(&config::commands_path(), name, command)?;
    println!("已保存收藏：{name}");
    Ok(())
}
pub fn remove_favorite(name: &str) -> Result<()> {
    let removed = remove_favorite_at(&config::commands_path(), name)?;
    println!("已删除 {removed} 个同名收藏。");
    Ok(())
}

fn workflow_templates() -> Vec<CommandTemplate> {
    fn field(
        name: &str,
        label: &str,
        kind: &str,
        source: &str,
        flag: &str,
        required: bool,
    ) -> TemplateParameter {
        TemplateParameter {
            name: name.into(),
            label: label.into(),
            kind: kind.into(),
            source: source.into(),
            flag: flag.into(),
            required,
            ..Default::default()
        }
    }
    fn template(
        id: &str,
        name: &str,
        tokens: &[&str],
        description: &str,
        parameters: Vec<TemplateParameter>,
    ) -> CommandTemplate {
        CommandTemplate {
            id: format!("builtin:{id}"),
            name: name.into(),
            tokens: tokens.iter().map(|s| s.to_string()).collect(),
            description: format!("{description}；确认后只填回命令，不执行"),
            parameters,
            ..Default::default()
        }
    }
    let mut templates = vec![
        template(
            "git-switch",
            "切换 Git 分支",
            &["git", "switch", "{branch}"],
            "选择已有分支",
            vec![field(
                "branch",
                "目标分支",
                "dynamic",
                "git.branches",
                "",
                true,
            )],
        ),
        template(
            "git-create",
            "创建 Git 分支",
            &["git", "switch", "-c", "{branch}", "{base}"],
            "创建并切换分支；起点留空使用当前 HEAD",
            vec![
                field("branch", "新分支名称", "text", "", "", true),
                field("base", "起点（可选）", "dynamic", "git.refs", "", false),
            ],
        ),
        template(
            "git-worktree-add",
            "添加 Git worktree 工作目录",
            &["git", "worktree", "add", "{path}", "{branch}", "{base}"],
            "指定新工作目录；新分支留空使用已有分支或 Git 默认值",
            vec![
                field("path", "工作目录", "directory", "", "", true),
                field("branch", "新分支（可选）", "text", "", "-b", false),
                field(
                    "base",
                    "已有分支或起点（可选）",
                    "dynamic",
                    "git.refs",
                    "",
                    false,
                ),
            ],
        ),
        template(
            "git-worktree-select",
            "进入 Git worktree 工作目录",
            &["Set-Location", "{path}"],
            "选择已有 worktree 路径",
            vec![field(
                "path",
                "工作目录",
                "dynamic",
                "git.worktrees",
                "",
                true,
            )],
        ),
        template(
            "git-log",
            "查看 Git 提交日志",
            &["git", "log", "--oneline", "{revision}", "--", "{path}"],
            "按引用或文件筛选提交",
            vec![
                field(
                    "revision",
                    "分支或引用（可选）",
                    "dynamic",
                    "git.refs",
                    "",
                    false,
                ),
                field("path", "文件路径（可选）", "file", "", "", false),
            ],
        ),
        template(
            "git-diff",
            "查看 Git 差异",
            &["git", "diff", "{revision}", "--", "{path}"],
            "比较工作区与指定引用；引用留空比较暂存区",
            vec![
                field(
                    "revision",
                    "比较引用（可选）",
                    "dynamic",
                    "git.refs",
                    "",
                    false,
                ),
                field("path", "文件路径（可选）", "file", "", "", false),
            ],
        ),
        template(
            "uv-venv",
            "创建 Python uv 虚拟环境",
            &["uv", "venv", "{path}", "{python}"],
            "创建环境；目录留空使用 .venv，可指定 Python 版本",
            vec![
                field("path", "环境目录（可选）", "directory", "", "", false),
                field(
                    "python",
                    "Python 版本（可选）",
                    "text",
                    "",
                    "--python",
                    false,
                ),
            ],
        ),
        template(
            "uv-sync",
            "同步 Python uv 项目依赖",
            &["uv", "sync", "{group}"],
            "从项目清单同步环境；可指定依赖组",
            vec![field(
                "group",
                "依赖组（可选）",
                "dynamic",
                "python.groups",
                "--group",
                false,
            )],
        ),
        template(
            "uv-run",
            "运行 Python uv 项目脚本",
            &["uv", "run", "{script}"],
            "选择 pyproject.toml 中声明的脚本；发现过程不运行脚本",
            vec![field(
                "script",
                "项目脚本",
                "dynamic",
                "python.scripts",
                "",
                true,
            )],
        ),
        template(
            "uv-pytest",
            "运行 Python uv pytest 测试",
            &["uv", "run", "pytest", "{path}", "{filter}"],
            "静态发现测试路径；筛选留空运行所选路径下的全部测试",
            vec![
                field(
                    "path",
                    "测试路径（可选）",
                    "dynamic",
                    "python.tests",
                    "",
                    false,
                ),
                field("filter", "测试名称表达式（可选）", "text", "", "-k", false),
            ],
        ),
    ];
    for (action, name) in [
        ("build", "构建 Rust Cargo 工作区"),
        ("test", "运行 Rust Cargo 测试"),
    ] {
        let mut tokens = vec!["cargo", action, "{package}", "{features}"];
        let mut fields = vec![
            field(
                "package",
                "包（留空使用默认成员）",
                "dynamic",
                "cargo.packages",
                "-p",
                false,
            ),
            field(
                "features",
                "特性（可选）",
                "dynamic",
                "cargo.features",
                "--features",
                false,
            ),
        ];
        if action == "test" {
            tokens.push("{target}");
            fields.push(field(
                "target",
                "测试目标（可选）",
                "dynamic",
                "cargo.tests",
                "--test",
                false,
            ));
        }
        templates.push(template(
            &format!("cargo-{action}"),
            name,
            &tokens,
            "候选随所选包更新；Shift+Tab 返回修改前置字段",
            fields,
        ));
    }
    for manager in ["npm", "pnpm", "yarn", "bun"] {
        templates.push(template(
            &format!("{manager}-run"),
            &format!("运行 {manager} 项目脚本"),
            &[manager, "run", "{script}"],
            "从 package.json 的 scripts 中选取脚本名，预览不会运行脚本",
            vec![field(
                "script",
                "项目脚本",
                "dynamic",
                &format!("{manager}.scripts"),
                "",
                true,
            )],
        ));
    }
    templates.extend([
        template(
            "compose-up",
            "启动 Compose 服务",
            &["docker", "compose", "up", "-d", "{service}"],
            "-d 表示后台运行，执行后可能创建容器和网络",
            vec![field(
                "service",
                "服务名称",
                "dynamic",
                "docker.services",
                "",
                true,
            )],
        ),
        template(
            "compose-logs",
            "查看 Compose 服务日志",
            &["docker", "compose", "logs", "-f", "{service}"],
            "-f 持续跟踪日志，按 Ctrl+C 停止",
            vec![field(
                "service",
                "服务名称",
                "dynamic",
                "docker.services",
                "",
                true,
            )],
        ),
        template(
            "ps-find",
            "查找文件",
            &["Get-ChildItem", "-File", "-Recurse", "{path}", "{pattern}"],
            "递归枚举文件，用 *.rs 等通配符筛选",
            vec![
                field("path", "起始目录", "directory", "", "-LiteralPath", false),
                field("pattern", "文件名模式", "text", "", "-Filter", true),
            ],
        ),
        template(
            "codex-review",
            "审查分支改动",
            &["codex", "review", "{base}"],
            "与基准分支比较，执行后 Codex 可能将代码提交给模型服务",
            vec![field(
                "base",
                "基准分支",
                "dynamic",
                "git.refs",
                "--base",
                true,
            )],
        ),
    ]);
    templates.extend([
        template(
            "ps-search",
            "搜索文件内容",
            &["Select-String", "-SimpleMatch", "{path}", "{pattern}"],
            "在指定文件中按普通文本查找匹配行",
            vec![
                field("path", "文件路径", "file", "", "-LiteralPath", true),
                field("pattern", "搜索文字", "text", "", "-Pattern", true),
            ],
        ),
        template(
            "rg-search",
            "搜索项目文本",
            &["rg", "-n", "-F", "--", "{pattern}", "{path}"],
            "用 ripgrep 搜索普通文本，目录留空时搜索当前项目",
            vec![
                field("pattern", "搜索文字", "text", "", "", true),
                field("path", "搜索目录", "directory", "", "", false),
            ],
        ),
        template(
            "ros2-run",
            "运行 ROS 2 节点",
            &["ros2", "run", "{package}", "{executable}"],
            "先选择本机 ROS 2 包，再选择其中的可执行程序",
            vec![
                field(
                    "package",
                    "含可执行程序的 ROS 2 包",
                    "dynamic",
                    "ros2.run",
                    "",
                    true,
                ),
                field(
                    "executable",
                    "ROS 2 可执行程序",
                    "dynamic",
                    "ros2.run",
                    "",
                    true,
                ),
            ],
        ),
        template(
            "ros2-launch",
            "启动 ROS 2 应用",
            &["ros2", "launch", "{package}", "{launch}"],
            "从已加载的工作区选择包及其启动文件",
            vec![
                field(
                    "package",
                    "含启动文件的 ROS 2 包",
                    "dynamic",
                    "ros2.launch",
                    "",
                    true,
                ),
                field(
                    "launch",
                    "ROS 2 启动文件",
                    "dynamic",
                    "ros2.launch",
                    "",
                    true,
                ),
            ],
        ),
        template(
            "conda-run",
            "在 Conda 环境运行",
            &["conda", "run", "{env}", "{command}"],
            "选择本地环境后输入程序名",
            vec![
                field(
                    "env",
                    "环境名称",
                    "dynamic",
                    "conda.environments",
                    "-n",
                    true,
                ),
                field("command", "程序名", "text", "", "", true),
            ],
        ),
        template(
            "compose-exec",
            "进入 Compose 服务",
            &["docker", "compose", "exec", "{service}", "{command}"],
            "选择项目服务，指定要运行的 Shell",
            vec![
                field(
                    "service",
                    "服务名称",
                    "dynamic",
                    "docker.compose.service",
                    "",
                    true,
                ),
                TemplateParameter {
                    default: "sh".into(),
                    values: vec!["sh".into(), "bash".into()],
                    ..field("command", "Shell 名称", "text", "", "", false)
                },
            ],
        ),
        template(
            "kube-exec",
            "进入 Kubernetes 容器",
            &["kubectl", "exec", "-it", "{pod}", "--", "{command}"],
            "手动填写 Pod 名称和要运行的 Shell",
            vec![
                field("pod", "Pod 名称", "text", "", "", true),
                TemplateParameter {
                    default: "sh".into(),
                    values: vec!["sh".into(), "bash".into()],
                    ..field("command", "Shell 名称", "text", "", "", false)
                },
            ],
        ),
    ]);
    templates.extend(blueberry_guide::PRESETS.iter().map(|p| {
        let params = p
            .field
            .into_iter()
            .map(|arg| {
                let label = if arg.required {
                    arg.label.to_owned()
                } else {
                    format!("{}（可选）", arg.label)
                };
                field(
                    arg.name,
                    &label,
                    arg.kind,
                    arg.source,
                    arg.flag,
                    arg.required,
                )
            })
            .collect();
        template(p.id, p.terms[0], p.tokens, p.description, params)
    }));
    for t in &mut templates {
        t.tags = blueberry_guide::terms(&t.id)
            .iter()
            .map(|s| s.to_string())
            .collect();
    }
    templates
}

/// Preview the same typed templates used by the in-editor command palette.
pub fn guide(config_path: Option<&Path>, options: blueberry_cli::Guide) -> Result<u32> {
    let mode = match options.shell {
        blueberry_cli::Shell::Bash | blueberry_cli::Shell::Zsh => {
            crate::invocation::ArgumentMode::Posix
        }
        blueberry_cli::Shell::Fish => crate::invocation::ArgumentMode::Fish,
        shell if shell.powershell() => crate::invocation::ArgumentMode::PowerShell,
        _ => bail!("向导预览支持 PowerShell、Bash、Zsh 和 Fish"),
    };
    if !options.json
        && options.shell.powershell()
        && options.values.is_empty()
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
    {
        return run(config_path, options.query.as_deref());
    }
    let original = options.query.as_deref().unwrap_or("").trim();
    let query = original.to_lowercase();
    let values = blueberry_guide::assignments(&options.values).map_err(anyhow::Error::msg)?;
    let mut items = workflow_templates();
    let settings = config::load(config_path)?;
    let view = GuideView::new(options.shell, settings.english(""));
    items.retain_mut(|t| view.adapt_shell(t));
    let exact = items
        .iter()
        .find(|t| {
            t.id == query
                || t.id.strip_prefix("builtin:") == Some(&query)
                || t.name.to_lowercase() == query
                || presentation::translation(&t.id)
                    .is_some_and(|(title, _)| title.eq_ignore_ascii_case(&query))
                || t.tags.iter().any(|tag| tag.to_lowercase() == query)
        })
        .map(|t| t.id.clone());
    if let Some(id) = exact {
        items.retain(|t| t.id == id)
    } else if !query.is_empty() {
        let search = intent::Search::new(original);
        let project = intent::Context::new(&env::current_dir()?, None);
        let mut ranked = templates_as_commands(items)
            .into_iter()
            .filter_map(|mut item| Some((search.rank(&mut item, &project)?, item.template?)))
            .collect::<Vec<_>>();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        if ranked.first().is_some_and(|r| r.0 >= 200.) {
            ranked.truncate(1)
        }
        items = ranked.into_iter().map(|(_, t)| t).collect();
    }
    anyhow::ensure!(
        (values.is_empty() && !options.choices) || items.len() == 1,
        "请先指定唯一的向导名称，匹配了 {} 个模板",
        items.len()
    );
    let mut result = Vec::new();
    for mut item in items {
        let language = settings.english(item.tokens.first().map_or("", String::as_str));
        GuideView::new(options.shell, language).translate(&mut item);
        for key in values.keys() {
            anyhow::ensure!(
                item.parameters.iter().any(|p| &p.name == key),
                "未知字段 {key}"
            )
        }
        let missing = item
            .parameters
            .iter()
            .filter(|p| {
                p.required
                    && p.default.is_empty()
                    && values.get(&p.name).is_none_or(String::is_empty)
            })
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>();
        let mut suggestions = BTreeMap::new();
        if options.choices {
            let cwd = env::current_dir()?;
            let environment = env::vars().collect();
            let mut form = TemplateForm::new(item.clone())?;
            while let Some(field) = form.current().cloned() {
                let ctx = form.provider_context();
                if !values.contains_key(&field.name)
                    && settings.dynamic_for(&ctx.command)
                    && matches!(
                        field.kind.as_str(),
                        "dynamic" | "file" | "directory" | "enum"
                    )
                {
                    let choices = match parameter_suggestions(&field, &ctx, &cwd, &environment) {
                        Ok(items) => {
                            serde_json::json!({"values":items.into_iter().take(100).collect::<Vec<_>>()})
                        }
                        Err(error) => serde_json::json!({"error":error}),
                    };
                    suggestions.insert(field.name.clone(), choices);
                }
                if field.required && !values.contains_key(&field.name) {
                    break;
                }
                form.submit(values.get(&field.name).map(String::as_str).unwrap_or(""))?;
            }
        }
        let command = if values.is_empty() && !missing.is_empty() {
            None
        } else {
            Some(item.render_with_mode(&values, mode)?)
        };
        if options.json {
            result.push(serde_json::json!({"id":item.id,"name":item.name,"description":item.description,"parameters":item.parameters,"missing":missing,"choices":suggestions,"preview":item.preview(),"command":command}));
        } else {
            println!(
                "{}  {}\n  {}",
                item.name,
                command.unwrap_or_else(|| item.preview()),
                item.description
            );
        }
    }
    if options.json {
        println!("{}", serde_json::to_string_pretty(&result)?)
    }
    Ok(0)
}

fn builtins(view: GuideView) -> Vec<SavedCommand> {
    let mut templates = workflow_templates();
    templates.retain_mut(|t| view.adapt_shell(t));
    for t in &mut templates {
        view.translate(t);
    }
    templates_as_commands(templates)
}

fn actions() -> Vec<SavedCommand> {
    [
        (
            "打开设置",
            "blueberry config edit",
            "调整外观、补全和快捷键",
        ),
        (
            "管理工具",
            "blueberry tools",
            "查看工具入口、规则和学习状态",
        ),
        ("运行诊断", "blueberry doctor", "检查配置、适配器和安装状态"),
        (
            "审查项目命令包",
            "blueberry packs review",
            "预览当前仓库的声明式操作与变更",
        ),
        ("重新运行引导", "blueberry setup", "重新选择常用初始设置"),
    ]
    .into_iter()
    .map(|(n, c, d)| SavedCommand {
        name: n.into(),
        command: if config::development_root().is_some() {
            let next = std::env::current_exe().ok().is_some_and(|p| {
                p.file_stem()
                    .is_some_and(|s| s.eq_ignore_ascii_case("blueberry-next"))
            });
            c.replacen(
                "blueberry ",
                if next {
                    "blueberry-next "
                } else {
                    "blueberry-dev "
                },
                1,
            )
        } else {
            c.into()
        },
        description: d.into(),
        tags: vec!["Blueberry 操作".into()],
        kind: HubKind::Action,
        template: None,
    })
    .collect()
}

const HISTORY_BYTE_BUDGET: u64 = 16 * 1024 * 1024;
fn read_history_file_limited(path: &Path, limit: usize) -> (Vec<String>, bool) {
    read_history_file_budget(path, limit, HISTORY_BYTE_BUDGET)
}
fn read_history_file_budget(path: &Path, limit: usize, budget: u64) -> (Vec<String>, bool) {
    let Ok(mut file) = fs::File::open(path) else {
        return (Vec::new(), false);
    };
    let Ok(length) = file.metadata().map(|meta| meta.len()) else {
        return (Vec::new(), false);
    };
    let start = length.saturating_sub(budget);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return (Vec::new(), false);
    }
    let mut bytes = Vec::new();
    if file.take(budget).read_to_end(&mut bytes).is_err() {
        return (Vec::new(), false);
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut skip_partial = start > 0;
    for line in text.lines() {
        if skip_partial {
            if !line.ends_with('`') {
                skip_partial = false;
            }
            continue;
        }
        current.push_str(line);
        if current.ends_with('`') {
            current.pop();
            current.push('\n');
        } else if !current.trim().is_empty() {
            lines.push(std::mem::take(&mut current));
        }
    }
    if !current.trim().is_empty() {
        lines.push(current)
    }
    let partial = start > 0 || lines.len() > limit;
    if lines.len() > limit {
        lines.drain(..lines.len() - limit);
    }
    (lines, partial)
}
pub fn read_history_file(path: &Path) -> Vec<String> {
    read_history_file_limited(path, 20_000).0
}

fn history_files() -> Vec<PathBuf> {
    let Some(root) = env::var_os("APPDATA").map(PathBuf::from) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(root.join("Microsoft/Windows/PowerShell/PSReadLine")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("txt"))
        .collect()
}

pub fn merged_history(limit: usize, session: &[String], exact_path: Option<&Path>) -> Vec<String> {
    merged_history_with_status(limit, session, exact_path).0
}
pub fn merged_history_with_status(
    limit: usize,
    session: &[String],
    exact_path: Option<&Path>,
) -> (Vec<String>, bool) {
    let (commands, partial, _) = history_snapshot(limit, session, exact_path);
    (commands, partial)
}

pub(crate) fn history_snapshot(
    limit: usize,
    session: &[String],
    exact_path: Option<&Path>,
) -> (Vec<String>, bool, Vec<String>) {
    let files = exact_path
        .map(|p| vec![p.to_path_buf()])
        .unwrap_or_default();
    let mut partial = false;
    let mut lines = Vec::new();
    for path in &files {
        let (values, truncated) = read_history_file_limited(path, limit);
        lines.extend(values);
        partial |= truncated;
    }
    lines.extend(session.iter().cloned());
    let names =
        crate::environment::history_names(lines.iter().rev().take(limit).map(String::as_str));
    let mut seen = HashSet::new();
    let values = lines
        .into_iter()
        .rev()
        .filter(|line| blueberry_history::eligible(line) && seen.insert(line.clone()))
        .take(limit)
        .collect();
    (values, partial, names)
}

fn history(limit: usize) -> Vec<SavedCommand> {
    let mut values = history_files()
        .iter()
        .flat_map(|path| read_history_file_limited(path, limit).0)
        .collect::<Vec<_>>();
    let mut seen = HashSet::new();
    values.reverse();
    values
        .into_iter()
        .filter(|line| blueberry_history::eligible(line) && seen.insert(line.clone()))
        .take(limit)
        .map(|command| SavedCommand {
            name: command.lines().next().unwrap_or("").to_owned(),
            command,
            description: "PSReadLine 历史".into(),
            tags: Vec::new(),
            kind: HubKind::History,
            template: None,
        })
        .collect()
}

pub fn run(config_path: Option<&Path>, query: Option<&str>) -> Result<u32> {
    let settings = config::load(config_path)?;
    let saved = load_commands(&config::commands_path())?;
    let mut items = saved.favorites;
    items.extend(templates_as_commands(saved.templates));
    items.extend(project_templates_as_commands(
        crate::packs::approved_templates(&std::env::current_dir()?)?,
    ));
    let view = GuideView::new(blueberry_cli::Shell::Pwsh, settings.english(""));
    items.extend(builtins(view));
    items.extend(view.actions());
    if settings.history.use_native() {
        items.extend(history(settings.workbench.history_limit));
    }
    let mut query = query.unwrap_or("").trim().to_owned();
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        let words = query.to_lowercase();
        for item in items.iter().filter(|i| hub_match(i, &words)).take(100) {
            println!("{}\t{}", item.command, item.name);
        }
        return Ok(0);
    }
    let screen = crate::terminal_ui::ScreenGuard::enter(false)?;
    let mut selected = 0usize;
    let mut preview = false;
    let command = loop {
        let visible = items
            .iter()
            .enumerate()
            .filter(|(_, item)| hub_match(item, &query.to_lowercase()))
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        selected = selected.min(visible.len().saturating_sub(1));
        let notice = visible
            .get(selected)
            .filter(|_| preview)
            .map(|&i| format!("预览：{}", items[i].command));
        crate::terminal_ui::ListScreen {
            title: "Blueberry 命令工作台",
            prompt: "输入名称、命令、中文用途或拼音首字母",
            notice: notice.as_deref().unwrap_or(""),
            help: "↑↓ 选择 · Enter 填写或复制 · Tab/F1 预览 · Esc 返回",
        }
        .draw(&settings, &query, visible.len(), selected, |i| {
            let item = &items[visible[i]];
            Candidate {
                label: item.name.clone(),
                description: item.command.clone(),
                detail: item.description.clone(),
                kind: CandidateKind::Command,
                ..Default::default()
            }
        })?;
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Esc => break None,
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break None,
                KeyCode::Char(ch)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    query.push(ch);
                    selected = 0;
                    preview = false
                }
                KeyCode::Backspace => {
                    query.pop();
                    selected = 0;
                    preview = false
                }
                KeyCode::Up => {
                    selected = selected
                        .checked_sub(1)
                        .unwrap_or(visible.len().saturating_sub(1))
                }
                KeyCode::Down => {
                    selected = if visible.is_empty() {
                        0
                    } else {
                        (selected + 1) % visible.len()
                    }
                }
                KeyCode::PageUp => selected = selected.saturating_sub(10),
                KeyCode::PageDown => {
                    selected = (selected + 10).min(visible.len().saturating_sub(1))
                }
                KeyCode::Tab | KeyCode::F(1) => preview = !preview,
                KeyCode::Enter => {
                    if let Some(index) = visible.get(selected) {
                        if items[*index].kind == HubKind::Project {
                            crate::packs::verify_approval(&std::env::current_dir()?)?;
                        }
                        if let Some(command) = fill_interactive(&items[*index], &settings)? {
                            if items[*index].kind == HubKind::Project {
                                crate::packs::verify_approval(&std::env::current_dir()?)?;
                            }
                            break Some(command);
                        }
                    }
                }
                _ => {}
            },
            Event::Paste(text) => {
                query.push_str(&text.replace(['\r', '\n'], " "));
                selected = 0
            }
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollUp => selected = selected.saturating_sub(3),
                MouseEventKind::ScrollDown => {
                    selected = (selected + 3).min(visible.len().saturating_sub(1))
                }
                _ => continue,
            },
            _ => {}
        }
    };
    drop(screen);
    if let Some(command) = command {
        copy_or_print(&command)?
    }
    Ok(0)
}

fn hub_match(item: &SavedCommand, query: &str) -> bool {
    let text = format!(
        "{} {} {} {}",
        item.name,
        item.command,
        item.description,
        item.tags.join(" ")
    )
    .to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
}
fn fill_interactive(item: &SavedCommand, settings: &config::Config) -> Result<Option<String>> {
    let template = item.template.clone().unwrap_or_else(|| CommandTemplate {
        command: item.command.clone(),
        ..Default::default()
    });
    let form = TemplateForm::new(template)?;
    if form.is_empty() {
        return Ok(Some(form.finish()?));
    }
    let mut ui = crate::workbench::Workbench::default();
    ui.open();
    ui.form = Some(form);
    let cwd = std::env::current_dir()?;
    let environment = std::env::vars().collect();
    let mut details = false;
    let mut refresh = true;
    loop {
        if refresh {
            refresh = false;
            ui.loading_values = false;
            let form = ui.form.as_mut().unwrap();
            if let Some(field) = form.current().filter(|f| f.needs_values()).cloned() {
                match parameter_suggestions(&field, &form.provider_context(), &cwd, &environment) {
                    Ok(values) => form.set_values(&field.name, values),
                    Err(error) => ui.error = Some(error),
                }
            }
        }
        let mut result = ui.completion(settings, "", 0, &[], false, false);
        let selected = ui.refreshed_selection(None, 0, &mut result);
        let items = &result.candidates;
        let view = ui.form_view(items, selected);
        let (cols, rows) = crossterm::terminal::size().unwrap_or((100, 30));
        let frame = crate::menu::render_with_state(
            items,
            selected,
            &ui.input,
            cols.saturating_sub(1),
            settings,
            crate::menu::MenuState {
                form: view.as_ref(),
                argument_hint: Some(&result.argument_hint),
                details,
                diagnostic: ui.error.as_deref(),
                ..Default::default()
            },
            rows.saturating_sub(4) as usize,
        );
        crate::terminal_ui::draw_screen(
            "Blueberry · 填写模板参数",
            &item.name,
            &frame,
            "",
            "确认后只复制或打印命令",
            cols,
            rows,
        )?;
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Esc => return Ok(None),
                KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => return Ok(None),
                KeyCode::BackTab => refresh = ui.back(),
                KeyCode::Enter => match ui.advance(&cwd, items.get(selected)) {
                    Ok(Some(command)) => return Ok(Some(command)),
                    Ok(None) => refresh = true,
                    Err(_) => {}
                },
                KeyCode::Tab => ui.complete_field(items, selected),
                KeyCode::F(1) => details = !details,
                KeyCode::Char(ch)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    ui.query_mut().unwrap().push(ch)
                }
                KeyCode::Backspace => {
                    ui.query_mut().unwrap().pop();
                }
                KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown => {
                    ui.move_form(
                        items,
                        selected,
                        matches!(key.code, KeyCode::Down | KeyCode::PageDown),
                        matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
                            .then_some(settings.ui.max_rows),
                    );
                }
                _ => {}
            },
            Event::Paste(text) => ui
                .query_mut()
                .unwrap()
                .push_str(&text.replace(['\r', '\n'], " ")),
            _ => {}
        }
    }
}
fn copy_or_print(command: &str) -> Result<()> {
    #[cfg(windows)]
    {
        use std::process::{Command, Stdio};
        if let Ok(mut child) = Command::new("clip.exe").stdin(Stdio::piped()).spawn() {
            if let Some(mut input) = child.stdin.take() {
                input.write_all(command.as_bytes())?
            }
            if child.wait().is_ok_and(|status| status.success()) {
                println!("已复制命令：{command}");
                return Ok(());
            }
        }
    }
    println!("{command}");
    Ok(())
}

pub fn candidates(settings: &config::Config, query: &str) -> Vec<Candidate> {
    let history = history(settings.workbench.history_limit)
        .into_iter()
        .map(|item| item.command)
        .collect::<Vec<_>>();
    candidates_with_history(settings, query, &history, None)
}

pub fn candidates_with_history(
    settings: &config::Config,
    query: &str,
    session: &[String],
    history_path: Option<&Path>,
) -> Vec<Candidate> {
    search_with_history(settings, query, session, history_path).0
}
pub fn search_with_history(
    settings: &config::Config,
    query: &str,
    session: &[String],
    history_path: Option<&Path>,
) -> (Vec<Candidate>, BTreeMap<String, CommandTemplate>) {
    search_with_history_guided(settings, query, session, history_path, None)
}
pub fn search_with_history_guided(
    settings: &config::Config,
    query: &str,
    session: &[String],
    history_path: Option<&Path>,
    guided: Option<CommandTemplate>,
) -> (Vec<Candidate>, BTreeMap<String, CommandTemplate>) {
    search_in(
        settings,
        query,
        session,
        history_path,
        guided,
        &intent::Context::default(),
        GuideView::new(blueberry_cli::Shell::Pwsh, settings.english("")),
    )
}
pub(crate) fn search_in(
    settings: &config::Config,
    query: &str,
    session: &[String],
    history_path: Option<&Path>,
    guided: Option<CommandTemplate>,
    project: &intent::Context,
    view: GuideView,
) -> (Vec<Candidate>, BTreeMap<String, CommandTemplate>) {
    let saved = cached_commands();
    let mut items = saved.favorites;
    if let Some(mut guided) = guided
        && view.adapt_shell(&mut guided)
    {
        view.translate(&mut guided);
        items.insert(0, guided_as_command(guided));
    }
    items.extend(templates_as_commands(saved.templates));
    items.extend(project_templates_as_commands(
        crate::packs::cached_templates(),
    ));
    items.extend(builtins(view));
    items.extend(view.actions());
    items.extend(
        (if settings.history.is_private() {
            vec![]
        } else {
            merged_history(
                settings.workbench.history_limit,
                session,
                history_path.filter(|_| settings.history.use_native()),
            )
        })
        .into_iter()
        .map(|command| SavedCommand {
            name: command.lines().next().unwrap_or("").to_owned(),
            command,
            description: if view.english {
                "Shell history"
            } else {
                "Shell 历史"
            }
            .into(),
            tags: Vec::new(),
            kind: HubKind::History,
            template: None,
        }),
    );
    let search = intent::Search::new(query);
    let mut scored = items
        .into_iter()
        .enumerate()
        .filter_map(|(index, mut item)| Some((search.rank(&mut item, project)?, index, item)))
        .collect::<Vec<_>>();
    if !query.is_empty() {
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    }
    let mut templates = BTreeMap::new();
    let candidates = scored
        .into_iter()
        .map(|(_, index, item)| (index, item))
        .take(settings.completion.max_results)
        .map(|(index, item)| {
            let id = if let Some(template) = &item.template {
                let key = if template.id.is_empty() {
                    format!("{}:{}", template.name, item.command)
                } else {
                    template.id.clone()
                };
                format!(
                    "hub:{}:{key}",
                    match item.kind {
                        HubKind::Project => "project",
                        HubKind::Guided => "guided",
                        _ => "template",
                    }
                )
            } else {
                format!("hub:{index}:{}", item.command)
            };
            let generated = matches!(item.kind, HubKind::Action | HubKind::Guided)
                || item.kind == HubKind::Template
                    && item
                        .template
                        .as_ref()
                        .is_some_and(|t| presentation::translation(&t.id).is_some());
            if let Some(template) = item.template {
                templates.insert(id.clone(), template);
            }
            let review = if item.kind == HubKind::Action && item.command == "blueberry packs review"
            {
                crate::packs::cached_review()
            } else {
                None
            };
            Candidate {
                label: item.name,
                insert_text: item.command.clone(),
                description: if review.is_some() {
                    crate::locale::text(view.english, "项目命令包来源、校验与批准差异；F1 查看")
                        .into_owned()
                } else {
                    item.description.clone()
                },
                kind: CandidateKind::Value,
                id,
                source: if item.kind == HubKind::History {
                    "Blueberry 工作台/历史".into()
                } else if item.kind == HubKind::Action {
                    "Blueberry 工作台/操作".into()
                } else if item.kind == HubKind::Template {
                    "Blueberry 工作台/模板".into()
                } else if item.kind == HubKind::Project {
                    "Blueberry 工作台/项目".into()
                } else if item.kind == HubKind::Guided {
                    "Blueberry 工作台/当前命令".into()
                } else {
                    "Blueberry 工作台".into()
                },
                detail: review.unwrap_or_else(|| {
                    let mut detail = format!(
                        "{}  {}",
                        if view.english { "Command" } else { "命令" },
                        item.command
                    );
                    if !item.tags.is_empty() && view.english && !generated {
                        detail.push_str(&format!("\nKeywords  {}", item.tags.join(", ")));
                    } else if !item.tags.is_empty() && !view.english {
                        detail.push_str(&format!("\n关键词  {}", item.tags.join("、")));
                    }
                    detail
                }),
                append_space: false,
                ..Default::default()
            }
        })
        .collect();
    (candidates, templates)
}

pub fn extend_suggestions(
    completion: &mut crate::model::Completion,
    settings: &config::Config,
    line: &str,
    history: &[String],
) {
    let extra = suggestions(settings, line, history);
    if extra.is_empty() {
        return;
    }
    let mut seen = completion
        .candidates
        .iter()
        .map(|c| c.insert_text.to_lowercase())
        .collect::<HashSet<_>>();
    completion.candidates.extend(
        extra
            .into_iter()
            .filter(|c| seen.insert(c.insert_text.to_lowercase())),
    );
    completion
        .candidates
        .truncate(settings.completion.max_results);
}

pub fn suggestions(settings: &config::Config, line: &str, session: &[String]) -> Vec<Candidate> {
    if !settings.workbench.suggestions || line.trim().is_empty() {
        return Vec::new();
    }
    let session = if settings.history.is_private()
        || !crate::trigger::history(settings, line.split_whitespace().next().unwrap_or_default())
    {
        &[][..]
    } else {
        session
    };
    let needle = line.to_lowercase();
    let saved = cached_commands();
    let mut values = saved
        .favorites
        .into_iter()
        .map(|item| (item.command, item.description, "收藏".to_owned()))
        .collect::<Vec<_>>();
    let scan_limit = settings
        .workbench
        .suggestion_limit
        .saturating_mul(20)
        .max(50)
        .min(settings.workbench.history_limit);
    values.extend(
        session
            .iter()
            .take(scan_limit)
            .filter(|s| blueberry_history::eligible(s))
            .cloned()
            .map(|command| (command, "最近使用".into(), "历史".into())),
    );
    let mut seen = HashSet::new();
    values
        .into_iter()
        .filter(|(command, _, _)| {
            command.to_lowercase().starts_with(&needle)
                && command != line
                && seen.insert(command.clone())
        })
        .take(settings.workbench.suggestion_limit)
        .enumerate()
        .map(|(index, (command, description, source))| Candidate {
            label: command.clone(),
            insert_text: command.clone(),
            description,
            kind: CandidateKind::Command,
            id: format!("suggestion:{source}:{index}:{command}"),
            source: format!("Blueberry/{source}"),
            match_reason: format!("来自{source}"),
            replacement: Some(crate::model::Replacement {
                start: 0,
                end: line.len(),
            }),
            append_space: false,
            ..Default::default()
        })
        .collect()
}

#[cfg(test)]
mod store_tests {
    use super::*;
    use std::{process::Command, time::Instant};

    #[test]
    fn malformed_or_future_commands_are_never_replaced() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("commands.toml");
        for text in [
            "schema_version = 2\n[[favorites]]\nname = 'old'\ncommand = 'git status'\n[[templates]]\nname = '",
            "schema_version = 99\n",
        ] {
            fs::write(&path, text)?;
            assert!(add_favorite_at(&path, "new", "cargo test").is_err());
            assert!(remove_favorite_at(&path, "old").is_err());
            assert_eq!(fs::read_to_string(&path)?, text);
        }
        Ok(())
    }

    #[test]
    fn edits_preserve_templates_comments_and_unknown_fields() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("commands.toml");
        fs::write(
            &path,
            "# user note\nschema_version = 2\ncustom = 'keep'\n\n[[templates]]\nid = 'build'\nname = 'Build'\ntokens = ['cargo', 'build']\n",
        )?;
        add_favorite_at(&path, "first", "git status")?;
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("# user note"));
        assert!(text.contains("custom = 'keep'"));
        assert!(text.contains("tokens = ['cargo', 'build']"));
        let before = text.clone();
        assert_eq!(remove_favorite_at(&path, "missing")?, 0);
        assert_eq!(fs::read_to_string(&path)?, before);
        assert_eq!(remove_favorite_at(&path, "first")?, 1);
        assert_eq!(load_commands(&path)?.favorites.len(), 0);
        Ok(())
    }

    #[test]
    fn concurrent_writers_keep_every_favorite() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("commands.toml");
        let threads = (0..12)
            .map(|index| {
                let path = path.clone();
                thread::spawn(move || {
                    add_favorite_at(&path, &format!("favorite-{index}"), "git status")
                })
            })
            .collect::<Vec<_>>();
        for thread in threads {
            thread.join().unwrap()?;
        }
        assert_eq!(load_commands(&path)?.favorites.len(), 12);
        Ok(())
    }

    #[test]
    fn external_edit_between_read_and_replace_aborts_without_overwrite() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("commands.toml");
        fs::write(&path, "schema_version = 2\n# original\n")?;
        let external = "schema_version = 2\n# external editor\n";
        let result = edit_commands(&path, |document| {
            document["favorites"] = Item::ArrayOfTables(ArrayOfTables::new());
            fs::write(&path, external)?;
            Ok(true)
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&path)?, external);
        assert!(fs::read_dir(directory.path())?.all(|entry| {
            !entry
                .map(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
                .unwrap_or(false)
        }));
        Ok(())
    }

    #[test]
    fn interrupted_writer_child() -> Result<()> {
        let Some(path) = std::env::var_os("BLUEBERRY_TEST_STORE_CHILD_PATH") else {
            return Ok(());
        };
        add_favorite_at(&PathBuf::from(path), "interrupted", "git status")
    }

    #[test]
    fn killed_process_after_sync_keeps_original_and_releases_lock() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("commands.toml");
        let marker = directory.path().join("writer-synced.signal");
        let original = "# preserve me\nschema_version = 2\n";
        fs::write(&path, original)?;
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "hub::store_tests::interrupted_writer_child",
                "--nocapture",
            ])
            .env("BLUEBERRY_TEST_STORE_CHILD_PATH", &path)
            .env("BLUEBERRY_TEST_STORE_PAUSE", &marker)
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while !marker.exists() {
            if let Some(status) = child.try_wait()? {
                bail!("writer exited before sync point: {status}");
            }
            if Instant::now() >= deadline {
                child.kill()?;
                let _ = child.wait();
                bail!("writer did not reach the synced temp file");
            }
            thread::sleep(Duration::from_millis(5));
        }
        child.kill()?;
        child.wait()?;
        assert_eq!(fs::read_to_string(&path)?, original);
        add_favorite_at(&path, "after-crash", "cargo test")?;
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("# preserve me"));
        assert!(text.contains("after-crash"));
        assert!(!text.contains("interrupted"));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn final_publication_rechecks_after_validation_and_never_clobbers_new_files() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("commands.toml");
        let temporary = directory.path().join("pending.tmp");
        let original = "schema_version = 2\n# before\n";
        let external = "schema_version = 2\n# edited\n";
        let next = "schema_version = 2\n# update\n";
        fs::write(&temporary, next)?;
        fs::write(&path, external)?;
        for stale in [None, Some(original)] {
            let error = publish_commands(&temporary, &path, stale).unwrap_err();
            assert!(error.to_string().contains("被外部修改"));
            assert_eq!(fs::read_to_string(&path)?, external);
            assert_eq!(fs::read_to_string(&temporary)?, next);
        }
        publish_commands(&temporary, &path, Some(external))?;
        assert_eq!(fs::read_to_string(&path)?, next);
        assert!(!temporary.exists());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn open_writer_prevents_publication_even_when_sharing_delete() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("commands.toml");
        let temporary = directory.path().join("pending.tmp");
        let original = "schema_version = 2\n";
        fs::write(&temporary, "# pending\n")?;
        fs::write(&path, original)?;
        let mut writer = fs::OpenOptions::new()
            .append(true)
            .share_mode(7)
            .open(&path)?;
        let error = publish_commands(&temporary, &path, Some(original)).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32));
        writer.write_all(b"# external\n")?;
        drop(writer);
        assert!(publish_commands(&temporary, &path, Some(original)).is_err());
        assert_eq!(
            fs::read_to_string(&path)?,
            format!("{original}# external\n")
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn denied_replacement_preserves_original() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("commands.toml");
        let original = "# preserve on sharing failure\nschema_version = 2\n";
        fs::write(&path, original)?;
        // An external reader that does not share delete models a Windows
        // access/sharing failure at the atomic replacement boundary.
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)?;
        assert!(add_favorite_at(&path, "blocked", "git status").is_err());
        assert_eq!(fs::read_to_string(&path)?, original);
        drop(held);
        add_favorite_at(&path, "allowed", "git status")?;
        assert_eq!(load_commands(&path)?.favorites.len(), 1);
        Ok(())
    }
}

#[cfg(test)]
mod template_tests {
    #[test]
    fn failed_final_render_keeps_the_current_field_editable() {
        let template = super::CommandTemplate {
            tokens: vec!["git".into(), "{branch}".into(), "bad{token}".into()],
            parameters: vec![super::TemplateParameter {
                name: "branch".into(),
                required: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut form = super::TemplateForm::new(template).unwrap();
        assert!(
            form.advance("main", false, std::path::Path::new("."))
                .is_err()
        );
        assert_eq!(form.current().unwrap().name, "branch");
        assert!(form.values.is_empty());
        assert!(
            form.advance("other", false, std::path::Path::new("."))
                .is_err()
        );
        assert_eq!(form.current().unwrap().name, "branch");
    }

    #[test]
    fn builtin_workflows_render_optional_flags_and_rewind_context() {
        let templates = super::workflow_templates();
        assert_eq!(templates.len(), 160);
        assert!(templates.iter().all(|t| !t.tags.is_empty()));
        let template = templates
            .iter()
            .find(|t| t.id == "builtin:cargo-test")
            .unwrap()
            .clone();
        let mut form = super::TemplateForm::new(template).unwrap();
        form.submit("example-package").unwrap();
        assert_eq!(
            form.provider_context().arguments,
            vec!["test", "-p", "example-package"]
        );
        assert!(
            form.preview()
                .contains("-p example-package --features {features}")
        );
        form.submit("").unwrap();
        form.submit("").unwrap();
        assert_eq!(form.finish().unwrap(), "cargo test -p example-package");
        assert!(form.back());
        assert!(form.back());
        assert!(form.back());
        form.submit("").unwrap();
        assert_eq!(form.provider_context().arguments, vec!["test"]);
        form.submit("中文 feature").unwrap();
        form.submit("integration").unwrap();
        assert_eq!(
            form.finish().unwrap(),
            "cargo test --features '中文 feature' --test integration"
        );
        for template in templates {
            let mut form = super::TemplateForm::new(template).unwrap();
            while let Some(field) = form.current() {
                let value = if field.name == "branch" {
                    "feature/中文"
                } else if field.required {
                    "中文 path"
                } else {
                    ""
                };
                form.submit(value).unwrap();
            }
            assert!(!form.finish().unwrap().contains('{'));
        }
    }

    use super::*;

    #[test]
    fn ros_launch_guide_requeries_after_a_package_change() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let prefix = dir.path();
        let index = prefix.join("share/ament_index/resource_index/packages");
        std::fs::create_dir_all(&index)?;
        for name in ["alpha", "bravo"] {
            std::fs::write(index.join(name), "")?;
            let launch = prefix.join("share").join(name).join("launch");
            std::fs::create_dir_all(&launch)?;
            std::fs::write(
                launch.join(format!("{name}.launch.py")),
                "raise Exception()",
            )?;
        }
        let env = BTreeMap::from([("AMENT_PREFIX_PATH".into(), prefix.display().to_string())]);
        let template = workflow_templates()
            .into_iter()
            .find(|t| t.id == "builtin:ros2-launch")
            .unwrap();
        let mut form = TemplateForm::new(template)?;
        let choices = |form: &TemplateForm| {
            parameter_suggestions(
                form.current().unwrap(),
                &form.provider_context(),
                prefix,
                &env,
            )
            .unwrap()
        };
        assert_eq!(choices(&form), ["alpha", "bravo"]);
        assert!(!form.submit("alpha")?);
        assert_eq!(choices(&form), ["alpha.launch.py"]);
        form.set_values("launch", choices(&form));
        assert!(form.back());
        assert!(!form.submit("bravo")?);
        assert!(form.current().unwrap().values.is_empty());
        assert_eq!(choices(&form), ["bravo.launch.py"]);
        assert!(form.submit("bravo.launch.py")?);
        assert_eq!(form.finish()?, "ros2 launch bravo bravo.launch.py");
        Ok(())
    }

    #[test]
    fn structured_context_supplies_packages_features_and_back_navigation() -> Result<()> {
        let directory = tempfile::tempdir()?;
        fs::write(
            directory.path().join("Cargo.toml"),
            "[package]\nname = 'fixture'\nversion = '0.1.0'\n[features]\nfast = []\n",
        )?;
        let mut form = TemplateForm::new(CommandTemplate {
            tokens: [
                "cargo",
                "test",
                "-p",
                "{package}",
                "--features",
                "{feature}",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            parameters: vec![
                TemplateParameter {
                    name: "package".into(),
                    kind: "dynamic".into(),
                    source: "cargo.packages".into(),
                    required: true,
                    ..Default::default()
                },
                TemplateParameter {
                    name: "feature".into(),
                    kind: "dynamic".into(),
                    source: "cargo.features".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        })?;
        let suggestions = parameter_suggestions(
            form.current().unwrap(),
            &form.provider_context(),
            directory.path(),
            &BTreeMap::new(),
        );
        assert!(
            suggestions
                .as_ref()
                .unwrap()
                .contains(&"fixture".to_owned()),
            "{suggestions:?}"
        );
        assert!(!form.submit("fixture")?);
        assert_eq!(
            form.provider_context().arguments,
            ["test", "-p", "fixture", "--features"]
        );
        assert!(
            parameter_suggestions(
                form.current().unwrap(),
                &form.provider_context(),
                directory.path(),
                &BTreeMap::new()
            )
            .unwrap()
            .contains(&"fast".to_owned())
        );
        form.set_values("feature", vec!["stale-feature".into()]);
        assert!(form.back());
        assert_eq!(form.current_value(), "fixture");
        assert!(!form.back());
        assert!(!form.submit("fixture")?);
        assert!(form.current().unwrap().values.is_empty());
        Ok(())
    }

    #[test]
    fn legacy_context_decodes_quoted_values_and_compose_uses_its_template() -> Result<()> {
        let mut form = TemplateForm::new(CommandTemplate {
            command: "cargo test -p {package} --features {feature}".into(),
            ..Default::default()
        })?;
        form.submit("package with spaces")?;
        assert_eq!(
            form.provider_context().arguments,
            ["test", "-p", "package with spaces", "--features"]
        );
        let directory = tempfile::tempdir()?;
        fs::write(
            directory.path().join("compose.yaml"),
            "services:\n  api:\n    image: fixture\n",
        )?;
        let form = TemplateForm::new(CommandTemplate {
            tokens: ["docker", "compose", "logs", "{service}"]
                .into_iter()
                .map(String::from)
                .collect(),
            parameters: vec![TemplateParameter {
                name: "service".into(),
                kind: "dynamic".into(),
                source: "docker.compose.service".into(),
                ..Default::default()
            }],
            ..Default::default()
        })?;
        assert!(
            parameter_suggestions(
                form.current().unwrap(),
                &form.provider_context(),
                directory.path(),
                &BTreeMap::new()
            )
            .unwrap()
            .contains(&"api".to_owned())
        );
        Ok(())
    }

    #[test]
    fn structured_form_applies_defaults_optional_fields_and_enum_rules() -> Result<()> {
        let template = CommandTemplate {
            tokens: vec![
                "cargo".into(),
                "test".into(),
                "-p".into(),
                "{package}".into(),
                "{mode}".into(),
                "{optional}".into(),
            ],
            parameters: vec![
                TemplateParameter {
                    name: "package".into(),
                    label: "包".into(),
                    required: true,
                    ..Default::default()
                },
                TemplateParameter {
                    name: "mode".into(),
                    kind: "enum".into(),
                    default: "fast".into(),
                    values: vec!["fast".into(), "slow".into()],
                    ..Default::default()
                },
                TemplateParameter {
                    name: "optional".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut form = TemplateForm::new(template)?;
        assert!(form.submit("").is_err());
        assert!(!form.submit("my package")?);
        assert!(form.submit("invalid").is_err());
        assert!(!form.submit("")?);
        assert!(form.submit("")?);
        assert_eq!(form.finish()?, "cargo test -p 'my package' fast");
        Ok(())
    }

    #[test]
    fn legacy_command_form_keeps_placeholder_behavior() -> Result<()> {
        let mut form = TemplateForm::new(CommandTemplate {
            command: "git switch -c <BRANCH>".into(),
            ..Default::default()
        })?;
        assert!(!form.is_empty());
        assert!(form.submit("feature's work")?);
        assert_eq!(form.finish()?, "git switch -c 'feature''s work'");
        Ok(())
    }

    #[test]
    fn guided_form_preserves_existing_text_and_suffix() -> Result<()> {
        let line = "cargo test -p --release";
        let cursor = "cargo test -p".len();
        let template = guided_template(line, cursor).context("guided package form")?;
        let mut form = TemplateForm::new(template)?;
        assert!(form.submit("my crate")?);
        assert_eq!(form.finish()?, "cargo test -p 'my crate' --release");
        assert!(guided_template("cargo test -p | rm", cursor).is_none());
        assert!(guided_template("cargo test -pX", cursor).is_none());
        Ok(())
    }
}

#[cfg(test)]
mod history_tests {
    use super::*;

    #[test]
    fn tail_budget_discards_an_incomplete_multiline_record() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("history.txt");
        fs::write(
            &path,
            "old command with a very long prefix`\ncontinued old line\nnew`\npart\nlatest\n",
        )?;
        let (history, partial) = read_history_file_budget(&path, 10, 23);
        assert!(partial);
        assert_eq!(history, vec!["new\npart", "latest"]);
        Ok(())
    }
}
