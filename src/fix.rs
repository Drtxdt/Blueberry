//! Quick Fix is deliberately evidence-based. Never interpolate pasted output.
use crate::{command::CommandModel, model::Candidate, spec_catalog::Catalog};
use serde::Serialize;
#[cfg(any(windows, test))]
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[cfg(any(windows, test))]
#[derive(Clone, Debug)]
pub(crate) struct LastRun {
    line: String,
    cwd: PathBuf,
    success: bool,
}
#[cfg(any(windows, test))]
impl LastRun {
    pub fn capture(line: &str, cwd: &Path, success: bool) -> Option<Self> {
        blueberry_history::eligible(line).then(|| Self {
            line: line.to_owned(),
            cwd: cwd.to_owned(),
            success,
        })
    }
    pub fn failed_at(&self, cwd: &Path) -> Option<&str> {
        (!self.success && self.cwd == cwd).then_some(&self.line)
    }
}

#[derive(Debug, Serialize)]
pub struct FixSuggestion {
    pub id: &'static str,
    pub cause: &'static str,
    pub advice: &'static str,
    pub risk: &'static str,
    pub network: bool,
    pub source: String,
    pub command: Option<String>,
}
struct Rule {
    id: &'static str,
    contexts: &'static str,
    evidence: &'static str,
    cause: &'static str,
    advice: &'static str,
    command: &'static str,
    risk: &'static str,
    network: bool,
}
static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    include_str!("../specs/fixes.zh.txt")
        .lines()
        .filter_map(|line| {
            let mut p = line.split('|');
            Some(Rule {
                id: p.next()?,
                contexts: p.next()?,
                evidence: p.next()?,
                cause: p.next()?,
                advice: p.next()?,
                command: p.next()?,
                risk: p.next()?,
                network: p.next()? == "1",
            })
        })
        .collect()
});

fn source(context: &str) -> String {
    let (root, sub) = context.split_once(' ').unwrap_or((context, ""));
    match root {
        "git" if sub.is_empty() => "https://git-scm.com/docs/git".into(),
        "cargo" if sub.is_empty() => "https://doc.rust-lang.org/cargo/commands/".into(),
        "npm" if sub.is_empty() => {
            "https://docs.npmjs.com/cli/v11/configuring-npm/package-json".into()
        }
        "pnpm" if sub.is_empty() => "https://pnpm.io/package_json".into(),
        "docker" if sub.is_empty() => "https://docs.docker.com/engine/daemon/troubleshoot/".into(),
        "docker" if matches!(sub, "start" | "pull") => format!(
            "https://docs.docker.com/reference/cli/docker/{}/{sub}/",
            if sub == "pull" { "image" } else { "container" }
        ),
        "python" => "https://docs.python.org/3/using/cmdline.html".into(),
        "pip" => "https://pip.pypa.io/en/stable/cli/pip_install/".into(),
        "uv" => "https://docs.astral.sh/uv/reference/cli/".into(),
        "Import-Module" => {
            "https://learn.microsoft.com/powershell/module/microsoft.powershell.core/import-module"
                .into()
        }
        _ => crate::inspect::reference(context),
    }
}

pub fn suggest(line: &str, error: &str) -> Vec<FixSuggestion> {
    suggest_for(line, error, blueberry_cli::Shell::Pwsh)
}
pub fn suggest_for(line: &str, error: &str, shell: blueberry_cli::Shell) -> Vec<FixSuggestion> {
    let line = line.trim();
    if error.trim().is_empty()
        || error.len() > 8192
        || line.len() > 4096
        || line.contains([';', '|', '&', '\n', '\r', '\x60'])
    {
        return vec![];
    }
    let Some(model) = CommandModel::parse_for(line, line.len(), Catalog::builtin(), shell) else {
        return vec![];
    };
    let evidence = crate::knowledge::clean(error).to_ascii_lowercase();
    let mut results = vec![];
    for rule in RULES.iter() {
        if !shell.powershell() && rule.id.starts_with("ps.") {
            continue;
        }
        let Some(context) = rule.contexts.split(',').find(|&ctx| {
            model.context == ctx
                || model
                    .context
                    .strip_prefix(ctx)
                    .is_some_and(|t| t.starts_with(' '))
        }) else {
            continue;
        };
        if !rule
            .evidence
            .split('~')
            .any(|phrase| evidence.contains(phrase))
        {
            continue;
        }
        // Only audited literal commands. Preserve no arguments from an error or a dynamic expression.
        let command = if rule.command.is_empty()
            || model.arguments.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "-C" | "-f" | "--file" | "--manifest-path" | "--prefix" | "--project-directory"
                ) || a.starts_with("--file=")
                    || a.starts_with("--manifest-path=")
            }) {
            None
        } else if rule.id == "ps.parameter" {
            Some(format!("Get-Command -Syntax {context}"))
        } else {
            Some(rule.command.to_owned())
        };
        results.push(FixSuggestion {
            id: rule.id,
            cause: rule.cause,
            advice: rule.advice,
            risk: rule.risk,
            network: rule.network,
            source: source(context),
            command,
        });
    }
    if results.len() > 1 {
        for item in &mut results {
            item.command = None
        }
    }
    results
}

impl FixSuggestion {
    pub fn english(&mut self) {
        if let Some((cause, advice)) = include_str!("../specs/fixes.en.txt").lines().find_map(|l| {
            let (key, s) = l.split_once('|')?;
            (key == self.id).then(|| s.split_once('|')).flatten()
        }) {
            self.cause = cause;
            self.advice = advice;
            self.risk = if self.network {
                "Network or remote access"
            } else if self.risk == "只读" {
                "Read only"
            } else {
                "Review the impact before making changes"
            };
        }
    }
    pub fn details(&self) -> String {
        format!("{}\n{}", self.cause, self.instructions())
    }
    fn instructions(&self) -> String {
        if self.cause.is_ascii() {
            return format!("{}\nImpact  {}\n{}", self.advice, self.risk, self.source);
        }

        format!(
            "{}\n影响  {} · {}\n{}",
            self.advice,
            self.risk,
            if self.network {
                "涉及网络或远端"
            } else {
                "本地检查"
            },
            self.source
        )
    }
    fn row(&self) -> Candidate {
        Candidate {
            id: format!("fix:{}", self.id),
            label: self.command.clone().unwrap_or_else(|| self.cause.into()),
            description: if self.command.is_some() {
                self.cause.into()
            } else {
                "仅供核对，未提供可插入的命令".into()
            },
            insert_text: self.command.clone().unwrap_or_default(),
            detail: self.instructions(),
            source: "本地修复建议".into(),
            ..Default::default()
        }
    }
}
pub(crate) fn rows(
    line: &str,
    error: &str,
    shell: blueberry_cli::Shell,
    english: bool,
) -> Vec<Candidate> {
    let mut suggestions = suggest_for(line, error, shell);
    if english {
        for s in &mut suggestions {
            s.english();
        }
    }
    let mut rows = suggestions
        .iter()
        .map(FixSuggestion::row)
        .collect::<Vec<_>>();
    if rows.is_empty() {
        rows.push(Candidate {
            id: "fix:info".into(),
            label: if error.is_empty() {
                "粘贴一行错误信息"
            } else {
                "暂时没有可靠的建议"
            }
            .into(),
            description: "仅匹配当前命令和手动输入的报错，不读取终端输出或剪贴板".into(),
            detail:
                "请先删除凭据和敏感路径。支持 Git、Cargo、npm、pnpm、Docker、Python 和 PowerShell。"
                    .into(),
            source: "本地修复建议".into(),
            ..Default::default()
        })
    }
    if english {
        for row in &mut rows {
            row.source = "Local suggestion".into();
            if row.id == "fix:info" {
                row.label = if error.is_empty() {
                    "Paste one error line"
                } else {
                    "No reliable suggestion"
                }
                .into();
                row.description = "Only the command and pasted text are checked locally.".into();
                row.detail = "Remove credentials and private paths first.".into();
            } else if row.insert_text.is_empty() {
                row.description = "Review only. No edit is available.".into();
            }
        }
    }
    rows
}

#[test]
fn observation_excludes_secrets_success_and_other_directories() {
    let dir = Path::new("dir");
    assert!(!crate::config::Config::default().quick_fix.observe);
    for s in [" git push", "$env:TOKEN=123", "npm --password=abc", "a\nb"] {
        assert!(LastRun::capture(s, dir, false).is_none());
    }
    let run = LastRun::capture("git push", dir, false).unwrap();
    assert_eq!(run.failed_at(dir), Some("git push"));
    assert_eq!(run.failed_at(Path::new("dir2")), None);
    assert_eq!(
        LastRun::capture("git push", dir, true)
            .unwrap()
            .failed_at(dir),
        None
    );
}
