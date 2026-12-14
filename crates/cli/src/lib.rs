//! CLI surface shared with shell adapters and integration tests.
use clap::{Args, ValueEnum};
#[derive(Clone, Copy, PartialEq, Eq, Debug, ValueEnum)]
pub enum Shell {
    Pwsh,
    Powershell,
    Bash,
    Zsh,
    Fish,
    #[value(alias = "nushell")]
    Nu,
    Xonsh,
    Cmd,
}

impl Shell {
    pub fn powershell(self) -> bool {
        matches!(self, Self::Pwsh | Self::Powershell)
    }
}

#[derive(Args)]
pub struct Guide {
    /// 中文意图、拼音首字母或模板名，例如 xjbqhfz
    pub query: Option<String>,
    /// 填写字段，可重复。例如 --set branch=feature/demo
    #[arg(long = "set", value_name = "KEY=VALUE")]
    pub values: Vec<String>,
    /// 预览指定 Shell 的参数引号（PowerShell、Bash、Zsh）。
    #[arg(long, value_enum, default_value = "pwsh")]
    pub shell: Shell,
    /// 查询唯一向导的本地字段候选，配合 --json。
    #[arg(long, requires = "json")]
    pub choices: bool,
    #[arg(long)]
    pub json: bool,
}
#[derive(Args)]
#[group(required = true, multiple = false)]
pub struct Migration {
    /// Validate and show the migration plan without writing files.
    #[arg(long)]
    pub check: bool,
    /// Save the original bytes before upgrading the configuration.
    #[arg(long)]
    pub apply: bool,
    /// Restore the last backup if the migrated settings have not changed.
    #[arg(long)]
    pub rollback: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Scope {
    All,
    Directory,
    Project,
    Session,
}
#[derive(Args)]
pub struct History {
    pub query: Option<String>,
    #[arg(long, value_enum, default_value = "project")]
    pub scope: Scope,
    /// Filter by a session identifier (see --scope all --json).
    #[arg(long, required_if_eq("scope", "session"))]
    pub session: Option<String>,
    /// Only include commands the editor reported as successful.
    #[arg(long)]
    pub success: bool,
    #[arg(long,default_value_t=30,value_parser=clap::value_parser!(u32).range(1..=2000))]
    pub limit: u32,
    #[arg(long)]
    pub json: bool,
}
