//! On-demand inspection. No shell evaluation, network lookups or history reads.
use crate::{
    command::{ArgumentBinding, CommandModel},
    model::{Candidate, CandidateKind, Replacement},
    spec_catalog::Catalog,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::LazyLock,
};

#[derive(Debug, Clone, Serialize)]
pub struct Help {
    pub purpose: &'static str,
    pub example: &'static str,
    pub caution: &'static str,
    pub url: String,
}

pub(crate) fn reference(context: &str) -> String {
    let (tool, sub) = context.split_once(' ').unwrap_or((context, ""));
    match tool {
        "git" => format!("https://git-scm.com/docs/git-{sub}"),
        "cargo" if matches!(sub, "fmt" | "clippy") => format!(
            "https://github.com/rust-lang/{}",
            if sub == "fmt" {
                "rustfmt"
            } else {
                "rust-clippy"
            }
        ),
        "cargo" => format!("https://doc.rust-lang.org/cargo/commands/cargo-{sub}.html"),
        "npm" => format!("https://docs.npmjs.com/cli/v11/commands/npm-{sub}/"),
        "pnpm" => format!("https://pnpm.io/cli/{sub}"),
        "docker" => format!(
            "https://docs.docker.com/reference/cli/docker/{}/",
            match sub {
                "run" | "logs" | "exec" => format!("container/{sub}"),
                "ps" => "container/ls".into(),
                "build" => "buildx/build".into(),
                _ => sub.replace(' ', "/"),
            }
        ),
        "cmake" => "https://cmake.org/cmake/help/latest/manual/cmake.1.html".into(),
        "make" => "https://www.gnu.org/software/make/manual/".into(),
        "ninja" => "https://ninja-build.org/manual.html".into(),
        "gcc" | "g++" => "https://gcc.gnu.org/onlinedocs/gcc/".into(),
        "clang" | "clang++" => "https://clang.llvm.org/docs/UsersManual.html".into(),
        "cd" => {
            "https://www.gnu.org/software/bash/manual/html_node/Bourne-Shell-Builtins.html".into()
        }
        "snap" => "https://snapcraft.io/docs/snap-commands".into(),
        "tmux" | "systemctl" | "journalctl" => {
            format!("https://man7.org/linux/man-pages/man1/{tool}.1.html")
        }
        "apt" | "apt-cache" | "apt-get" => {
            format!("https://manpages.debian.org/stable/apt/{tool}.8.en.html")
        }
        "dpkg" => "https://manpages.debian.org/stable/dpkg/dpkg.1.en.html".into(),
        _ if tool.starts_with(|c: char| c.is_ascii_lowercase()) => {
            format!("https://manpages.debian.org/{tool}")
        }
        _ => format!(
            "https://learn.microsoft.com/powershell/module/microsoft.powershell.{}/{}",
            if matches!(
                tool,
                "Select-String" | "Get-FileHash" | "Invoke-WebRequest" | "Invoke-RestMethod"
            ) {
                "utility"
            } else if matches!(tool, "Get-Command" | "Get-Help") {
                "core"
            } else {
                "management"
            },
            tool.to_ascii_lowercase()
        ),
    }
}
static HELP: LazyLock<BTreeMap<&str, Help>> = LazyLock::new(|| {
    include_str!("../specs/knowledge.zh.txt")
        .lines()
        .filter_map(|l| {
            let mut cols = l.split('|');
            let name = cols.next()?;
            Some((
                name,
                Help {
                    purpose: cols.next()?,
                    example: cols.next()?,
                    caution: cols.next()?,
                    url: reference(name),
                },
            ))
        })
        .collect()
});
static HELP_EN: LazyLock<BTreeMap<&str, Help>> = LazyLock::new(|| {
    include_str!("../specs/knowledge.en.txt")
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('|');
            let key = fields.next()?;
            let original = HELP.get(key)?;
            Some((
                key,
                Help {
                    purpose: fields.next()?,
                    caution: fields.next()?,
                    ..original.clone()
                },
            ))
        })
        .collect()
});

fn help_for(context: &str, english: bool) -> Option<&'static Help> {
    if english && let Some(help) = HELP_EN.get(context) {
        return Some(help);
    }
    HELP.get(context)
}

impl Help {
    pub fn details(&self, english: bool) -> String {
        let (example, caution) = if english {
            ("Example", "Caution")
        } else {
            ("示例", "注意")
        };
        format!(
            "{example}  {}\n{caution}  {}\n{}",
            self.example, self.caution, self.url
        )
    }
}
pub(crate) fn extra(
    line: &str,
    cursor: usize,
    c: Option<&Candidate>,
    english: bool,
    shell: blueberry_cli::Shell,
) -> Option<String> {
    let c = c?;
    let m = CommandModel::parse_for(line, cursor, Catalog::builtin(), shell)?;
    let context = if c.kind == CandidateKind::Subcommand {
        format!("{} {}", m.context, c.label)
    } else {
        m.context.clone()
    };
    let h = help_for(&context, english).or_else(|| help_for(&m.context, english))?;
    let mut text = format!("{}\n{}", h.purpose, h.details(english));
    if let Some(f) = m
        .fields
        .iter()
        .find(|f| f.span.start <= cursor && cursor <= f.span.end && !f.missing)
    {
        let label = if english {
            crate::locale::term(&f.label)
        } else {
            &f.label
        };
        text = format!("{label}  {}\n{text}", f.display_value(&f.value, english))
    }
    Some(text)
}
#[derive(Debug, Clone, Serialize)]
pub struct Diagnostic {
    pub severity: &'static str,
    pub code: &'static str,
    pub span: Replacement,
    pub message: String,
    pub advice: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    #[serde(flatten)]
    pub model: CommandModel,
    pub help: Option<Help>,
    pub diagnostics: Vec<Diagnostic>,
    pub explanation: Vec<String>,
}

fn project_values(
    model: &CommandModel,
    field: &ArgumentBinding,
    cwd: &Path,
) -> Option<Vec<String>> {
    if !matches!(
        field.provider.as_str(),
        "npm.scripts"
            | "pnpm.scripts"
            | "cargo.features"
            | "cargo.packages"
            | "cargo.tests"
            | "cargo.bins"
            | "docker.compose.service"
    ) || model.arguments.iter().any(|a| {
        a.contains("://") || a.starts_with("\\\\") || a.starts_with("//") || a.contains('$')
    }) {
        return None;
    }
    let ctx = model.provider_context(field);
    let mut query = crate::providers::ProjectQuery::new(
        0,
        ctx.command,
        ctx.arguments,
        "",
        cwd,
        Default::default(),
    );
    query.provider = Some(field.provider.clone());
    let result = crate::providers::collect(&query, &false.into());
    if result.incomplete
        || !result.diagnostics.is_empty()
        || result.candidates.is_empty()
        || result.candidates.len() >= 100
    {
        return None;
    }
    Some(result.candidates.into_iter().map(|c| c.value).collect())
}

fn active(f: &ArgumentBinding) -> bool {
    f.kind != "switch" || f.value == "开启"
}

pub fn inspect(model: CommandModel, cwd: Option<&Path>) -> Inspection {
    let help = HELP.get(model.context.as_str()).cloned();
    let mut explanation = vec![format!(
        "{}  {}",
        model.context,
        help.as_ref()
            .map_or(model.description.as_str(), |h| h.purpose)
    )];
    let mut diagnostics = vec![];
    let mut seen = BTreeSet::new();
    let mut checked = BTreeSet::new();
    let no_positional_required = model
        .arguments
        .iter()
        .any(|a| matches!(a.as_str(), "--help" | "-h"));
    let mut conflicts = BTreeSet::new();
    let has = |arg: &str| {
        model
            .fields
            .iter()
            .any(|other| active(other) && other.option == arg)
    };
    for f in model.fields.iter().filter(|f| active(f)) {
        let mut report = |severity, code, message, advice: &str| {
            diagnostics.push(Diagnostic {
                severity,
                code,
                span: f.span,
                message,
                advice: advice.to_owned(),
            })
        };
        let value = if f.missing { "未填写" } else { &f.value };
        explanation.push(format!(
            "{}  {}  {}",
            f.label,
            value,
            if f.editable {
                &f.description
            } else {
                "只读，保留原表达式"
            }
        ));
        if f.kind == "unknown" || f.kind == "option" {
            report(
                "warning",
                "unknown_option",
                format!("当前规格未识别 {}", f.value),
                &if f.choices.is_empty() {
                    "请核对工具版本和选项拼写".into()
                } else {
                    format!("可选 {}", f.choices.join("、"))
                },
            );
            continue;
        }
        if f.missing {
            if (!f.option.is_empty()
                || matches!(
                    model.context.as_str(),
                    "git switch" | "docker run" | "docker compose exec"
                ))
                && !no_positional_required
                && !(model.context == "git switch" && (has("--detach") || has("-d")))
            {
                report(
                    "error",
                    "missing_value",
                    format!("缺少{}", f.label),
                    "在编辑当前命令中填写该项",
                )
            }
            continue;
        }
        if !f.editable {
            continue;
        }
        if f.kind != "switch"
            && !f.choices.is_empty()
            && !f.choices.iter().any(|s| s.eq_ignore_ascii_case(&f.value))
        {
            report(
                "warning",
                "invalid_choice",
                format!("{} 的取值未收录", f.option),
                &format!("可选 {}", f.choices.join("、")),
            )
        }
        if f.kind != "port" && !f.option.is_empty() && !f.repeatable && !seen.insert(&f.option) {
            report(
                "warning",
                "duplicate_option",
                format!("{} 重复出现", f.option),
                "确认工具是否支持重复指定，或保留一项",
            )
        }
        for other in &f.conflicts {
            if has(other)
                && conflicts.insert((
                    std::cmp::min(&f.option, other),
                    std::cmp::max(&f.option, other),
                ))
            {
                report(
                    "error",
                    "conflict",
                    format!("{} 与 {} 互斥", f.option, other),
                    "请保留其中一项",
                )
            }
        }
        for required in &f.requires {
            if !has(required) {
                report(
                    "warning",
                    "requires",
                    format!("{} 依赖 {}", f.option, required),
                    "请核对所需的配套参数",
                )
            }
        }
        if f.label == "容器端口" && f.span.start > 0 && !model.line()[..f.span.start].ends_with(':')
        {
            report(
                "info",
                "automatic_port",
                "Docker 将分配主机端口".into(),
                "固定端口时可写 -p 127.0.0.1:8080:80",
            )
        }
        if let Some(path) = cwd
            && !f.provider.is_empty()
            && checked.len() < 6
            && checked.insert((&f.provider, &f.value))
            && !model.arguments.iter().any(|a| a == "--if-present")
            && let Some(values) = project_values(&model, f, path)
        {
            let list = if f.provider == "cargo.features" {
                f.value.split([',', ' ']).collect()
            } else {
                vec![f.value.as_str()]
            };
            for part in list {
                if !part.is_empty() && !part.contains('/') && !values.iter().any(|v| v == part) {
                    report(
                        "warning",
                        "project_resource",
                        format!("当前项目的{}列表里未找到 {part}", f.label),
                        &format!(
                            "请核对项目目录。可选 {}",
                            values[..values.len().min(6)].join("、")
                        ),
                    )
                }
            }
        }
    }
    Inspection {
        model,
        help,
        diagnostics,
        explanation,
    }
}
impl Inspection {
    pub fn english(&mut self) {
        self.model.description = self.model.display_description(true).to_owned();
        self.help = help_for(&self.model.context, true).cloned();
        if let Some(first) = self.explanation.first_mut() {
            let purpose = self
                .help
                .as_ref()
                .map_or(self.model.description.as_str(), |h| h.purpose);
            *first = format!("{}  {purpose}", self.model.context);
        }
        for (line, f) in self
            .explanation
            .iter_mut()
            .skip(1)
            .zip(self.model.fields.iter().filter(|f| active(f)))
        {
            let label = crate::locale::term(&f.label);
            let desc = f.display_description(true);
            *line = format!(
                "{label}  {}  {desc}",
                if f.missing {
                    "Missing"
                } else {
                    f.display_value(&f.value, true)
                }
            );
        }
        for issue in &mut self.diagnostics {
            let (message, advice) = match issue.code {
                "unknown_option" => (
                    "Unknown option",
                    "Check the spelling and your installed version",
                ),
                "invalid_choice" => ("Unrecognized value", "Choose a supported value"),
                "missing_value" => ("Missing argument", "Use Edit command to fill this field"),
                "duplicate_option" => (
                    "Duplicate option",
                    "Check whether this option is repeatable",
                ),
                "conflict" => ("Conflicting options", "Keep one of these options"),
                "requires" => ("Missing dependency", "Check the related options"),
                "automatic_port" => (
                    "Automatic host port",
                    "Specify a host port if a fixed mapping is required",
                ),
                "project_resource" => (
                    "Not found in this project",
                    "Check the project directory and available names",
                ),
                _ => continue,
            };
            let token = self
                .model
                .line()
                .get(issue.span.start..issue.span.end)
                .unwrap_or_default();
            issue.message = format!("{message}  {token}");
            issue.advice = advice.into();
        }
    }

    pub(crate) fn rows(&self, english: bool) -> Vec<Candidate> {
        let detail = self
            .help
            .as_ref()
            .map(|help| help.details(english))
            .unwrap_or_else(|| self.model.examples.join("\n"));
        let mut rows = vec![Candidate {
            id: "inspect:overview".into(),
            label: self.model.context.clone(),
            description: self
                .help
                .as_ref()
                .map_or_else(|| self.model.description.clone(), |h| h.purpose.into()),
            detail: detail.clone(),
            source: "命令解释".into(),
            ..Default::default()
        }];
        for (i, d) in self.diagnostics.iter().enumerate() {
            rows.push(Candidate {
                id: format!("inspect:issue:{i}"),
                label: format!(
                    "{}  {}",
                    if english {
                        d.severity
                    } else {
                        match d.severity {
                            "error" => "错误",
                            "warning" => "警告",
                            _ => "提示",
                        }
                    },
                    d.message
                ),
                description: d.advice.clone(),
                detail: detail.clone(),
                source: "语义诊断".into(),
                ..Default::default()
            })
        }
        for mut row in self
            .model
            .field_candidates(english)
            .into_iter()
            .zip(&self.model.fields)
            .filter_map(|(row, f)| active(f).then_some(row))
        {
            row.detail = detail.clone();
            row.id = format!("inspect:{}", row.id);
            row.source = "参数解释".into();
            rows.push(row);
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translated_help_keeps_every_example_and_link() {
        assert_eq!(HELP.len(), HELP_EN.len());
        assert_eq!(
            HELP_EN.len(),
            include_str!("../specs/knowledge.en.txt").lines().count()
        );
        for (key, original) in HELP.iter() {
            let english = &HELP_EN[key];
            assert_eq!(english.example, original.example);
            assert_eq!(english.url, original.url);
            assert!(!english.purpose.is_empty() && !english.caution.is_empty());
            assert!(english.caution.is_ascii() && english.purpose.is_ascii());
        }
    }
}
