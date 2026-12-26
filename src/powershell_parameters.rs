//! Offline signatures of stock PowerShell modules. No request to the live
//! runspace, module import or execution of a dynamic parameter block.
use crate::{
    model::{CandidateKind, InputContext},
    spec_catalog::Catalog,
    specs::{SpecCandidate, SpecResult},
};
use blueberry_cli::Shell;
use std::{collections::HashMap, sync::LazyLock};

pub(crate) fn editor(path: &std::path::Path) -> Shell {
    if path
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("powershell"))
    {
        Shell::Powershell
    } else {
        Shell::Pwsh
    }
}

#[derive(Clone, Copy)]
struct Signature {
    command: &'static str,
    kind: CandidateKind,
    fields: &'static str,
}
type Table = HashMap<String, Signature>;

fn table(text: &'static str) -> Table {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let (command, rest) = line.split_once('\t').unwrap();
            let (kind, fields) = rest.split_once('\t').unwrap();
            let kind = match kind {
                "Function" => CandidateKind::Function,
                "Cmdlet" => CandidateKind::Cmdlet,
                _ => unreachable!("invalid bundled PowerShell signature"),
            };
            (
                command.to_ascii_lowercase(),
                Signature {
                    command,
                    kind,
                    fields,
                },
            )
        })
        .collect()
}

static DESKTOP: LazyLock<Table> =
    LazyLock::new(|| table(include_str!("../specs/powershell/windows-5.1.tsv")));
#[cfg(any(windows, test))]
static WINDOWS: LazyLock<Table> =
    LazyLock::new(|| table(include_str!("../specs/powershell/windows-7.tsv")));
#[cfg(any(not(windows), test))]
static UNIX: LazyLock<Table> =
    LazyLock::new(|| table(include_str!("../specs/powershell/linux-7.tsv")));

fn signatures(shell: Shell) -> Option<&'static Table> {
    match shell {
        Shell::Powershell => Some(&DESKTOP),
        #[cfg(windows)]
        Shell::Pwsh => Some(&WINDOWS),
        #[cfg(not(windows))]
        Shell::Pwsh => Some(&UNIX),
        _ => None,
    }
}

/// Provisional command names for the Windows direct host. Only stock cmdlets
/// from the matching edition qualify. Real functions and aliases come from
/// the runspace, never from a reference machine's parameter table.
pub(crate) fn stock_cmdlets(shell: Shell) -> Vec<crate::model::ShellCommand> {
    let Some(table) = signatures(shell) else {
        return Vec::new();
    };
    let mut commands: Vec<_> = table
        .values()
        .filter(|sig| sig.kind == CandidateKind::Cmdlet)
        .map(|sig| crate::model::ShellCommand {
            name: sig.command.into(),
            kind: "Cmdlet".into(),
            definition: String::new(),
        })
        .collect();
    commands.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    commands
}

const COMMON: &str = "Verbose:SwitchParameter::vb Debug:SwitchParameter::db ErrorAction:ActionPreference::ea WarningAction:ActionPreference::wa InformationAction:ActionPreference::infa ErrorVariable:String::ev WarningVariable:String::wv InformationVariable:String::iv OutVariable:String::ov OutBuffer:Int32::ob PipelineVariable:String::pv";
const PROGRESS: &str = "ProgressAction:ActionPreference::proga";

#[derive(Clone, Copy)]
struct Parameter {
    name: &'static str,
    kind: &'static str,
    sets: u32,
    aliases: &'static str,
}

impl Parameter {
    fn parse(text: &'static str) -> Self {
        let mut parts = text.split(':');
        let name = parts.next().unwrap();
        let kind = parts.next().unwrap();
        let sets = match parts.next() {
            None | Some("") => u32::MAX,
            Some(mask) => u32::from_str_radix(mask, 16).unwrap(),
        };
        Self {
            name,
            kind,
            sets,
            aliases: parts.next().unwrap_or_default(),
        }
    }

    fn matches(self, word: &str) -> bool {
        self.name.eq_ignore_ascii_case(word)
            || (!self.aliases.is_empty()
                && self
                    .aliases
                    .split(',')
                    .any(|a| a.eq_ignore_ascii_case(word)))
    }

    fn is_switch(self) -> bool {
        self.kind == "SwitchParameter"
    }

    fn candidate(self, command: &str) -> SpecCandidate {
        let name = format!("-{}", self.name);
        let key = format!("{command} {name}");
        let description = describe(self.name, self.kind);
        let mut detail = format!("{description}。\n格式：{key}");
        if !self.is_switch() {
            detail.push_str(&format!(" <{}>", self.kind));
        }
        SpecCandidate {
            name,
            key,
            kind: CandidateKind::Option,
            description: description.into(),
            detail,
            source: "builtin".into(),
            provider: None,
            append_space: true,
        }
    }
}

fn parameters(sig: Signature, shell: Shell) -> Vec<Parameter> {
    let (local, common) = sig
        .fields
        .split_once('*')
        .map_or((sig.fields, false), |(s, _)| (s, true));
    local
        .split_ascii_whitespace()
        .chain(if common { COMMON } else { "" }.split_ascii_whitespace())
        .chain((common && shell == Shell::Pwsh).then_some(PROGRESS))
        .map(Parameter::parse)
        .collect()
}

fn starts(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
}

fn resolve(params: &[Parameter], arg: &str) -> Option<Parameter> {
    let word = arg.strip_prefix('-')?.split(':').next()?;
    if word.is_empty() {
        return None;
    }
    if let Some(param) = params.iter().find(|p| p.matches(word)) {
        return Some(*param);
    }
    // Only an unambiguous native abbreviation can consume a parameter.
    let mut matches = params.iter().filter(|p| starts(p.name, word));
    let found = matches.next()?;
    matches.next().is_none().then_some(*found)
}

fn value_result(command: &str, param: Parameter, prefix: &str) -> SpecResult {
    let path = matches!(
        param.name,
        "LiteralPath"
            | "Path"
            | "FilePath"
            | "WorkingDirectory"
            | "DestinationPath"
            | "OutputFile"
            | "OutFile"
            | "Destination"
    );
    let mut result = SpecResult {
        context: command.to_owned(),
        argument_hint: format!("{command} -{} <{}>", param.name, param.kind),
        path_values: path,
        directories_only: param.name == "WorkingDirectory",
        ..Default::default()
    };
    let choices: &[&str] = match param.kind {
        "ActionPreference" => &["Continue", "SilentlyContinue", "Stop", "Inquire", "Ignore"],
        "ConfirmImpact" => &["None", "Low", "Medium", "High"],
        "FileSystemCmdletProviderEncoding" | "Encoding" if param.name == "Encoding" => {
            &["utf8", "unicode", "ascii", "utf32", "bigendianunicode"]
        }
        _ => &[],
    };
    for value in choices.iter().filter(|v| starts(v, prefix)) {
        result.candidates.push(SpecCandidate {
            name: value.to_string(),
            key: format!("{command} -{} {value}", param.name),
            kind: CandidateKind::Value,
            description: describe(param.name, param.kind).into(),
            detail: format!("格式：{command} -{} {value}", param.name),
            source: "builtin".into(),
            provider: None,
            append_space: true,
        });
    }
    result
}

/// A local definition or a learned signature is authoritative. Supplement
/// the smaller hand-written catalog only for actual PowerShell invocations.
pub(crate) fn extend(
    shell: Shell,
    command: &str,
    kind: Option<CandidateKind>,
    ctx: &InputContext,
    catalog: &Catalog,
    current: Option<SpecResult>,
    fuzzy: bool,
) -> Option<SpecResult> {
    if (!ctx.prefix.starts_with('-') && !ctx.arguments.last().is_some_and(|s| s.starts_with('-')))
        || ctx.prefix.starts_with("--")
        || ctx
            .arguments
            .iter()
            .any(|arg| matches!(arg.as_str(), "--" | "--%"))
        || current
            .as_ref()
            .is_some_and(|r| r.options_ended || !r.argument_hint.is_empty())
    {
        return current;
    }
    let Some(sig) = signatures(shell).and_then(|rows| rows.get(&command.to_ascii_lowercase()))
    else {
        return current;
    };
    if kind.is_some_and(|k| k != sig.kind)
        || catalog
            .canonical_command(command)
            .and_then(|n| catalog.nodes.get(&n))
            .is_some_and(|n| n.source != "builtin")
    {
        return current;
    }
    let params = parameters(*sig, shell);
    let mut active = u32::MAX;
    let mut used = Vec::new();
    let mut pending = None;
    for word in &ctx.arguments {
        let p = resolve(&params, word);
        if pending.take().is_some() && p.is_none() {
            continue;
        }
        let Some(p) = p else {
            continue;
        };
        active &= p.sets;
        used.push(p.name);
        if !p.is_switch() && !word.contains(':') {
            pending = Some(p);
        }
    }
    if !ctx.prefix.starts_with('-') {
        return pending
            .map(|p| value_result(sig.command, p, &ctx.prefix))
            .or(current);
    }
    if active == 0 {
        return current;
    }
    if let Some((key, prefix)) = ctx.prefix.split_once(':') {
        let Some(p) = resolve(&params, key) else {
            return current;
        };
        if p.is_switch() || p.sets & active == 0 || used.contains(&p.name) {
            return current;
        }
        let mut result = value_result(sig.command, p, prefix);
        if result.candidates.is_empty() {
            return current;
        }
        for candidate in &mut result.candidates {
            candidate.name = format!("{key}:{}", candidate.name);
        }
        return Some(result);
    }
    let node = catalog.nodes.get(sig.command);
    let mut result = current.unwrap_or_else(|| SpecResult {
        context: sig.command.into(),
        ..Default::default()
    });
    // An exact native alias such as -ea or -LP can have no textual
    // prefix in common with the full name. Keep its canonical key and
    // help, and offer only one spelling for the same parameter.
    let prefix = &ctx.prefix[1..];
    let alias = params
        .iter()
        .find(|p| p.matches(prefix) && !starts(p.name, prefix))
        .map(|p| p.name);
    result.candidates.retain_mut(|c| {
        if c.kind != CandidateKind::Option {
            return true;
        }
        let Some(p) = resolve(&params, &c.name) else {
            return true;
        };
        if active & p.sets == 0 || used.contains(&p.name) {
            return false;
        }
        if alias == Some(p.name) {
            c.name.clone_from(&ctx.prefix);
        }
        true
    });
    for p in params {
        if active & p.sets == 0
            || used.contains(&p.name)
            || (alias != Some(p.name)
                && crate::ranking::match_class(p.name, prefix, fuzzy).is_none())
            || node.is_some_and(|n| {
                n.options.iter().any(|opt| {
                    opt.names
                        .iter()
                        .any(|s| s.strip_prefix('-').is_some_and(|k| p.matches(k)))
                })
            })
        {
            continue;
        }
        let mut candidate = p.candidate(sig.command);
        if alias == Some(p.name) {
            candidate.name.clone_from(&ctx.prefix);
        }
        result.candidates.push(candidate);
    }
    Some(result)
}

fn describe(name: &str, kind: &str) -> &'static str {
    match name {
        "Name" => "按名称指定目标",
        "Path" => "指定路径，可使用通配符",
        "LiteralPath" => "按原样使用路径，不展开通配符",
        "FilePath" => "指定文件路径",
        "PSProvider" => "按 PowerShell 提供程序名称筛选",
        "PSDrive" => "指定 PowerShell 驱动器",
        "Force" => "强制处理通常受限制的项目",
        "WhatIf" => "预览操作而不更改目标",
        "Confirm" => "在更改目标前请求确认",
        "PassThru" => "在操作后返回结果对象",
        "Credential" => "指定用于身份验证的凭据对象",
        "InputObject" => "指定要处理的输入对象",
        "Property" => "选择对象属性或属性表达式",
        "Filter" => "设置提供程序使用的筛选条件",
        "Include" => "仅包含匹配指定模式的项目",
        "Exclude" => "排除匹配指定模式的项目",
        "Recurse" => "递归处理子项",
        "Depth" => "限制处理的嵌套层数",
        "Destination" => "指定目标位置",
        "DestinationPath" => "指定目标路径",
        "WorkingDirectory" => "设置进程的工作目录",
        "OutFile" => "将输出保存到文件",
        "NoClobber" => "避免覆盖现有文件",
        "Append" => "追加到已有内容末尾",
        "Encoding" => "选择文本编码",
        "Delimiter" => "指定数据的分隔符",
        "UseCulture" => "使用当前区域设置的列表分隔符",
        "Culture" => "指定区域设置",
        "CaseSensitive" => "比较时区分大小写",
        "Descending" => "按降序排列",
        "Top" => "只保留排序后的前几项",
        "Bottom" => "只保留排序后的最后几项",
        "Unique" => "只保留不同的结果",
        "Stable" => "保留排序键相同的项目的原顺序",
        "First" => "选择开头的若干项",
        "Last" => "选择末尾的若干项",
        "Skip" => "跳过开头的若干项",
        "Parent" => "返回上级路径",
        "Leaf" => "只返回路径的最后一段",
        "Resolve" => "先解析输入路径",
        "Raw" => "按原始格式返回内容",
        "AsString" => "将结果转换为字符串",
        "AsByteStream" => "按字节流处理内容",
        "DisplayError" => "在格式化输出中显示表达式错误",
        "Width" => "指定输出或窗口宽度",
        "View" => "选择格式化视图",
        "AsVT100EncodedString" => "返回带有终端样式的文本",
        "Empty" => "返回全零 GUID",
        "SkipLimitCheck" => "允许导入超过默认键数限制的数据文件",
        "Shuffle" => "随机打乱输入对象的顺序",
        "Verb" => "按命令动词筛选",
        "Noun" => "按命令名词筛选",
        "CommandType" => "按命令类别筛选",
        "Module" => "指定模块名称",
        "FullyQualifiedModule" => "指定带有版本信息的模块",
        "ListImported" => "只在当前会话已导入的命令中查找",
        "Syntax" => "显示命令语法",
        "Command" => "指定要处理的命令",
        "ScriptBlock" => "指定脚本块",
        "ArgumentList" => "指定要传递的参数列表",
        "Scope" => "指定生效的作用域",
        "Variable" => "指定变量名",
        "Id" => "按标识符选择目标",
        "InstanceId" => "指定实例标识符",
        "Description" => "指定或筛选描述信息",
        "Prefix" => "指定名称前缀",
        "Value" => "设置要使用的值",
        "Count" => "指定项目或操作的数量",
        "TypeName" => "指定类型名称",
        "ComputerName" => "指定目标计算机名",
        "TargetName" => "指定目标名称或地址",
        "Port" => "设置连接端口",
        "TimeoutSeconds" => "指定超时时间，单位为秒",
        "Timeout" => "设置等待超时",
        "Wait" => "等待操作结束",
        "ThrottleLimit" => "限制并发操作数量",
        "Session" => "指定 PowerShell 会话",
        "Status" => "设置进度条的状态文本",
        "Activity" => "设置进度条的任务标题",
        "PercentComplete" => "设置完成百分比",
        "Completed" => "标记进度已完成",
        "Message" => "指定消息文本",
        "Verbose" => "显示详细的运行信息",
        "Debug" => "显示调试消息",
        "ErrorAction" => "设置非终止错误的处理方式",
        "WarningAction" => "设置警告消息的处理方式",
        "InformationAction" => "设置信息消息的处理方式",
        "ProgressAction" => "设置进度消息的处理方式",
        "ErrorVariable" => "将错误保存到指定变量",
        "WarningVariable" => "将警告保存到指定变量",
        "InformationVariable" => "将信息消息保存到指定变量",
        "OutVariable" => "将输出另存到指定变量",
        "OutBuffer" => "设置管道输出的缓冲区大小",
        "PipelineVariable" => "将当前管道对象保存到变量",
        _ => match kind {
            "SwitchParameter" => "启用此 PowerShell 开关",
            "String" => "指定文本参数",
            "Int32" | "Int64" => "指定整数参数",
            "ScriptBlock" => "提供脚本块参数",
            "Boolean" => "设置布尔参数",
            "PSCredential" => "提供凭据对象",
            s if s.ends_with("[]") => "提供多个参数值",
            _ => "设置 PowerShell 参数值",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{engine::CommandIndex, model::ShellCommand};

    fn names(index: &CommandIndex, shell: Shell, line: &str, catalog: &Catalog) -> Vec<String> {
        let ctx = index.input_context(line, line.len());
        index
            .resolve_spec(&ctx, catalog, true, shell)
            .unwrap_or_default()
            .candidates
            .into_iter()
            .map(|c| c.name)
            .collect()
    }

    #[test]
    fn cold_command_names_are_stable_and_edition_scoped() {
        assert!(stock_cmdlets(Shell::Bash).is_empty());
        for shell in [Shell::Powershell, Shell::Pwsh] {
            let names = stock_cmdlets(shell);
            assert!(names.windows(2).all(|w| w[0].name < w[1].name));
            assert!(
                names
                    .iter()
                    .all(|c| c.kind == "Cmdlet" && c.definition.is_empty())
            );
            let has = |s: &str| names.iter().any(|c| c.name == s);
            assert!(has("Get-ChildItem") && has("Get-Date") && has("Sort-Object"));
            assert!(!has("Compress-Archive"));
            assert_eq!(
                has("Get-HotFix"),
                shell == Shell::Powershell || cfg!(windows)
            );
            assert_eq!(has("Get-WmiObject"), shell == Shell::Powershell);
        }
    }

    #[test]
    fn tables_are_well_formed_and_translated() {
        for (t, shell) in [
            (&*DESKTOP, Shell::Powershell),
            (&*WINDOWS, Shell::Pwsh),
            (&*UNIX, Shell::Pwsh),
        ] {
            assert!(t.len() >= 200);
            for sig in t.values() {
                let mut seen = std::collections::HashSet::new();
                for p in parameters(*sig, shell) {
                    assert!(!p.name.is_empty() && !p.kind.is_empty() && p.sets != 0);
                    assert!(
                        seen.insert(p.name.to_ascii_lowercase()),
                        "{} {}",
                        sig.command,
                        p.name
                    );
                    let row = p.candidate(sig.command);
                    assert!(
                        crate::locale::builtin_description(&row.key, &row.description).is_some(),
                        "{row:?}"
                    );
                    assert!(!row.name.contains(char::is_whitespace));
                }
            }
        }
    }

    #[test]
    fn only_the_selected_edition_can_supply_unlisted_parameters() {
        let index = CommandIndex::default();
        let has = |shell, line, expected: &str| {
            names(&index, shell, line, Catalog::builtin())
                .iter()
                .any(|s| s == expected)
        };
        assert!(has(Shell::Pwsh, "sort-object -to", "-Top"));
        assert!(!has(Shell::Powershell, "Sort-Object -To", "-Top"));
        assert!(!has(Shell::Bash, "Sort-Object -To", "-Top"));
        assert!(has(Shell::Powershell, "Get-HotFix -D", "-Description"));
        assert!(has(Shell::Powershell, "Get-Verb -V", "-Verb"));
        assert_eq!(
            has(Shell::Pwsh, "Get-HotFix -D", "-Description"),
            cfg!(windows)
        );
        assert!(has(Shell::Pwsh, "Format-List -Progr", "-ProgressAction"));
        assert!(!has(
            Shell::Powershell,
            "Format-List -Progr",
            "-ProgressAction"
        ));
        assert_eq!(
            editor(std::path::Path::new("PowerShell.EXE")),
            Shell::Powershell
        );
        assert_eq!(editor(std::path::Path::new("pwsh")), Shell::Pwsh);
    }

    #[test]
    fn native_aliases_and_parameter_sets_preserve_valid_choices() {
        let mut index = CommandIndex::default();
        index.replace_shell_commands(vec![ShellCommand {
            name: "one".into(),
            kind: "Alias".into(),
            definition: "Get-Item".into(),
        }]);
        let check = |line, expected: &str| {
            names(&index, Shell::Pwsh, line, Catalog::builtin())
                .iter()
                .any(|s| s == expected)
        };
        assert!(check("one -cre", "-Credential"));
        assert!(check("one -ea", "-ea"));
        assert!(check("one -lp", "-lp"));
        assert!(!check("one -Path file -LP", "-LP"));
        assert!(!check("one -ErrorAction Stop -ea", "-ea"));
        assert!(!check("one -LP file -pa", "-Path"));
        assert!(!check("one -literalpath:test -li", "-LiteralPath"));
        assert!(!check("one -ea Continue -err", "-ErrorAction"));
        assert!(check("one -ErrorAction Si", "SilentlyContinue"));
        assert!(check("one -ea:Si", "-ea:SilentlyContinue"));
        assert!(check("one -erroraction:St", "-erroraction:Stop"));
        assert!(check("one -ErrorAction:Stop -verb", "-Verbose"));
        assert!(!check("Sort-Object -Top 2 -Bot", "-Bottom"));
        assert!(!check("Sort-Object -Bot 2 -To", "-Top"));
        assert!(!check("one -- -Cred", "-Credential"));
        assert!(!check("one --% -Cred", "-Credential"));
        assert_eq!(
            names(&index, Shell::Pwsh, "Sort-Object -P", Catalog::builtin())
                .iter()
                .filter(|s| s.as_str() == "-Property")
                .count(),
            1
        );
    }

    #[test]
    fn exact_parameter_aliases_reuse_keys_and_help_across_catalogs() {
        let index = CommandIndex::default();
        for (line, alias, name) in [
            ("Get-Item -Ea", "-Ea", "-ErrorAction"),
            ("Get-Content -LP", "-LP", "-LiteralPath"),
            ("Get-ChildItem -pSpAth", "-pSpAth", "-LiteralPath"),
        ] {
            let ctx = index.input_context(line, line.len());
            let result = index
                .resolve_spec(&ctx, Catalog::builtin(), true, Shell::Pwsh)
                .unwrap();
            let key = format!("{} {name}", ctx.command);
            let rows: Vec<_> = result.candidates.iter().filter(|c| c.key == key).collect();
            assert_eq!(rows.len(), 1, "{line}");
            assert_eq!(rows[0].name, alias);
            assert!(rows[0].detail.contains(name), "{line}");
        }
    }

    #[test]
    fn aliases_and_fuzzy_matches_are_distinct_between_editions() {
        let index = CommandIndex::default();
        let candidates = |shell, line: &str, fuzzy| {
            let ctx = index.input_context(line, line.len());
            index
                .resolve_spec(&ctx, Catalog::builtin(), fuzzy, shell)
                .unwrap_or_default()
                .candidates
                .into_iter()
                .filter(|c| c.key.ends_with(" -LiteralPath"))
                .map(|c| c.name)
                .collect::<Vec<_>>()
        };
        for line in ["Get-Item -LP", "Get-Content -LP", "Get-ChildItem -LP"] {
            assert_eq!(candidates(Shell::Pwsh, line, true), ["-LP"]);
            assert_eq!(candidates(Shell::Powershell, line, true), ["-LiteralPath"]);
        }
        assert!(candidates(Shell::Powershell, "Get-Item -LP", false).is_empty());
        for shell in [Shell::Powershell, Shell::Pwsh] {
            assert_eq!(candidates(shell, "Get-Item -PSPath", false), ["-PSPath"]);
        }
    }

    #[test]
    fn locally_defined_commands_own_their_parameters() {
        let mut index = CommandIndex::default();
        index.replace_shell_commands(vec![ShellCommand {
            name: "Sort-Object".into(),
            kind: "Function".into(),
            definition: String::new(),
        }]);
        assert!(
            !names(&index, Shell::Pwsh, "Sort-Object -To", Catalog::builtin())
                .iter()
                .any(|s| s == "-Top")
        );
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("local.toml"),r#"
schema_version = 1
[[nodes]]
path = "Sort-Object"
options = [{ name = "-Total", description = "自定义总数", detail = "用户选项", value_kind = "text" }]
"#).unwrap();
        let catalog = Catalog::load_user_dir(dir.path()).unwrap();
        assert_eq!(
            names(
                &CommandIndex::default(),
                Shell::Pwsh,
                "Sort-Object -To",
                &catalog
            ),
            ["-Total"]
        );
    }
}
