//! PowerShell name completion is local to the confirmed buffer. Do not use
//! values from the process, PSReadLine, or a previous command as insertions.
use crate::model::{Candidate, CandidateKind, Completion, InputContext};
use std::collections::{BTreeMap, HashSet};

const COMMON: &[(&str, &str)] = &[
    ("HTTP_PROXY", "HTTP 请求使用的代理地址"),
    ("HTTPS_PROXY", "HTTPS 请求使用的代理地址"),
    ("NO_PROXY", "跳过代理的主机列表，用逗号分隔"),
    ("PATH", "查找可执行文件的目录列表"),
    ("USERPROFILE", "Windows 用户主目录"),
    ("TEMP", "临时文件目录"),
    ("PSModulePath", "PowerShell 模块搜索路径"),
    ("CARGO_HOME", "Cargo 的配置和缓存目录"),
    ("RUSTUP_HOME", "Rust 工具链目录"),
    ("RUST_LOG", "Rust 应用的日志过滤规则"),
    ("NODE_OPTIONS", "Node.js 启动选项"),
    ("NPM_CONFIG_REGISTRY", "npm 包仓库地址"),
    ("PYTHONPATH", "Python 模块搜索路径"),
    ("VIRTUAL_ENV", "当前 Python 虚拟环境目录"),
    ("GIT_EDITOR", "Git 使用的文本编辑器"),
    ("ALL_PROXY", "通用代理地址"),
];

/// Complete identifiers only. Preserve the user's surrounding quotes, suffix,
/// assignment value and any unrelated command text.
pub(crate) fn posix(
    line: &str,
    cursor: usize,
    ctx: &InputContext,
    environment: &BTreeMap<String, String>,
) -> Option<Completion> {
    if ctx.suppressed {
        return None;
    }
    let token = line.get(ctx.replace_start..cursor)?;
    let assignment = ctx.command == "export" && !token.starts_with('$');
    let (start, prefix, braced) = if assignment {
        if token.contains('=') {
            return Some(Completion::default());
        }
        (ctx.replace_start, token, false)
    } else {
        let i = token.rfind('$')?;
        let before = &token[..i];
        let mut quote = None;
        let mut escape = false;
        for c in before.chars() {
            if escape {
                escape = false;
                continue;
            }
            if c == '\\' && quote != Some('\'') {
                escape = true;
                continue;
            }
            if quote == Some(c) {
                quote = None
            } else if quote.is_none() && matches!(c, '\'' | '"') {
                quote = Some(c)
            }
        }
        if escape || quote == Some('\'') {
            return None;
        }
        let raw = &token[i + 1..];
        (
            ctx.replace_start + i,
            raw.strip_prefix('{').unwrap_or(raw),
            raw.starts_with('{'),
        )
    };
    let valid = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    if !prefix.bytes().all(valid) {
        return None;
    }
    let mut end = cursor
        + line
            .get(cursor..)?
            .bytes()
            .take_while(|b| valid(*b))
            .count();
    if braced && line[end..].starts_with('}') {
        end += 1
    }
    let equals = assignment && !line[end..].starts_with('=');
    let mut result = Completion {
        replace_start: start,
        replace_end: end,
        ..Default::default()
    };
    let mut seen = HashSet::new();
    for (name, description) in COMMON
        .iter()
        .copied()
        .filter(|(k, _)| !matches!(*k, "USERPROFILE" | "PSModulePath" | "TEMP"))
        .chain([
            ("HOME", "当前用户的主目录"),
            ("SHELL", "登录 Shell"),
            ("EDITOR", "首选文本编辑器"),
            ("LANG", "界面语言与区域"),
            ("PWD", "当前工作目录"),
        ])
        .chain(
            environment
                .keys()
                .map(|k| (k.as_str(), "当前会话的环境变量")),
        )
    {
        if !name.starts_with(prefix)
            || !safe_name(name)
            || !name.bytes().all(valid)
            || name.as_bytes()[0].is_ascii_digit()
            || !seen.insert(name)
        {
            continue;
        }
        let insert = if assignment {
            format!("{name}{}", if equals { "=" } else { "" })
        } else if braced {
            format!("${{{name}}}")
        } else {
            format!("${name}")
        };
        result.candidates.push(Candidate {
            id: format!("shell.env:{name}"),
            label: insert.clone(),
            insert_text: insert,
            description: description.into(),
            source: "shell.env".into(),
            ..Default::default()
        });
        if result.candidates.len() == 128 {
            break;
        }
    }
    Some(result)
}

const PROXY_PAIR: &str =
    r#"$env:HTTP_PROXY="http://127.0.0.1:7897"; $env:HTTPS_PROXY="http://127.0.0.1:7897""#;

// A braced variable can legally contain spaces and parentheses. Never copy
// anything that could close or escape it or inject terminal control codes.
pub(crate) fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && !name.chars().any(char::is_control)
        && !name.contains(['{', '}', '`', '$', '"', '\'', ':', '=', ';', '/', '\\'])
        && !name
            .get(..10)
            .is_some_and(|s| s.eq_ignore_ascii_case("BLUEBERRY_"))
}

/// Only examine a leading reference or assignment. In particular, never look
/// for more names inside the right-hand side, even after a literal semicolon.
pub(crate) fn history_names<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    lines
        .filter_map(|line| {
            if line.len() > 4096 || !line.get(..5)?.eq_ignore_ascii_case("$env:") {
                return None;
            }
            let rest = &line[5..];
            let name = rest.split([' ', '\t', '=']).next()?;
            let tail = rest[name.len()..].trim_start();
            if (!tail.is_empty() && !tail.starts_with('='))
                || !crate::paths::simple_environment_name(name)
                || !safe_name(name)
                || !blueberry_history::eligible(name)
                || !seen.insert(name.to_ascii_lowercase())
            {
                return None;
            }
            Some(name.to_owned())
        })
        .take(64)
        .collect()
}

fn proxy_template(before: &str, raw: &str) -> Option<Candidate> {
    // Templates only occupy a complete statement. Never add a second
    // statement to an argument, expression, quoted string or mid-line edit.
    let previous = before.trim_end();
    let (label, insert, description) = if previous.is_empty()
        && raw
            .get(..17)
            .is_some_and(|p| p.eq_ignore_ascii_case("$env:HTTPS_PROXY="))
    {
        (
            "$env:HTTPS_PROXY",
            r#"$env:HTTPS_PROXY="http://127.0.0.1:7897""#.to_string(),
            "设置 HTTPS 代理，示例端口 7897",
        )
    } else if previous.is_empty() {
        (
            "$env:HTTP_PROXY + $env:HTTPS_PROXY",
            PROXY_PAIR.to_owned(),
            "同时设置 HTTP 和 HTTPS 代理，示例端口 7897",
        )
    } else {
        let assignment = previous
            .strip_suffix(';')?
            .trim_end()
            .rsplit(';')
            .next()?
            .trim();
        let (name, value) = assignment.split_once('=')?;
        let name = name.trim();
        let other = if name.eq_ignore_ascii_case("$env:HTTP_PROXY") {
            "$env:HTTPS_PROXY"
        } else if name.eq_ignore_ascii_case("$env:HTTPS_PROXY") {
            "$env:HTTP_PROXY"
        } else {
            return None;
        };
        // Reconstruct from the numeric port on this line only. Never echo a
        // URL containing credentials, a path, interpolation or arbitrary text.
        let value = value.trim();
        let quote = value.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
        let port = value
            .strip_prefix(quote)?
            .strip_suffix(quote)?
            .strip_prefix("http://127.0.0.1:")?;
        let port = port.parse::<std::num::NonZeroU16>().ok()?;
        (
            other,
            format!(r#"{other}="http://127.0.0.1:{port}""#),
            "沿用当前行的本地代理端口",
        )
    };
    if !insert.get(..raw.len())?.eq_ignore_ascii_case(raw) {
        return None;
    }
    Some(Candidate {
        id: format!("template:{label}"),
        label: if raw.contains('=') {
            insert.clone()
        } else {
            format!("{label} （赋值模板）")
        },
        insert_text: insert,
        description: description.into(),
        source: "PowerShell 模板".into(),
        ..Default::default()
    })
}

pub(crate) fn complete(
    line: &str,
    cursor: usize,
    ctx: &mut InputContext,
    environment: &BTreeMap<String, String>,
    history: &[String],
) -> Option<Completion> {
    if ctx.suppressed || !ctx.prefix.contains('$') {
        return None;
    }
    let token = line.get(ctx.replace_start..cursor)?;
    let at = token.rfind('$')?;
    let left = &token[..at];
    // The parser removes quoting and backticks from its decoded prefix. Use
    // the actual token for eligibility and replace only the variable span.
    let quoted = left.starts_with('"') && !left[1..].contains(['"', '`']);
    let raw = &token[at..];
    let braced = raw.starts_with("${");
    let namespace = if braced { "${env:" } else { "$env:" };
    let fragment = if raw.len() < namespace.len() {
        if !namespace.get(..raw.len())?.eq_ignore_ascii_case(raw) {
            return None;
        }
        ""
    } else {
        if !raw.get(..namespace.len())?.eq_ignore_ascii_case(namespace) {
            return None;
        }
        &raw[namespace.len()..]
    };
    let literal = !left.is_empty() && !quoted;
    if literal && !left.starts_with(['\'', '"', '`']) {
        return None;
    }
    if !literal && fragment.contains(['/', '\\']) && !fragment.contains('=') {
        return None;
    }
    let start = ctx.replace_start + at;
    let mut result = Completion {
        replace_start: start,
        replace_end: cursor,
        ..Default::default()
    };
    ctx.command_position = false;
    ctx.prefix = raw.to_owned();
    ctx.replace_start = start;
    ctx.replace_end = cursor;
    if literal {
        return Some(result);
    }
    let template = (!quoted && !braced && cursor == line.len())
        .then(|| proxy_template(&line[..start], raw))
        .flatten();
    if fragment.contains('=') {
        result.candidates.extend(template);
        return Some(result);
    }
    let fragment = fragment
        .strip_suffix('}')
        .unwrap_or(fragment)
        .to_lowercase();
    let mut seen = HashSet::new();
    let live: BTreeMap<_, _> = environment
        .keys()
        .filter(|name| safe_name(name))
        .map(|name| (name.to_lowercase(), name.as_str()))
        .collect();
    for name in history
        .iter()
        .map(String::as_str)
        .chain(COMMON.iter().map(|&(name, _)| name))
        .chain(live.values().copied())
    {
        let folded = name.to_lowercase();
        if !folded.starts_with(&fragment) || !seen.insert(folded.clone()) {
            continue;
        }
        let actual = live.get(&folded);
        let name = actual.copied().unwrap_or(name);
        let recent = history.iter().any(|s| s.eq_ignore_ascii_case(name));
        let source = match (actual.is_some(), recent) {
            (true, true) => "当前环境 · 最近使用",
            (true, false) => "当前 PowerShell 环境",
            (false, true) => "历史名称 · 未设置",
            (false, false) => "常用变量 · 未设置",
        };
        let description = COMMON
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map_or("环境变量名称", |&(_, desc)| desc);
        let insert = crate::paths::environment_name(name, braced);
        let label = if braced {
            insert.clone()
        } else {
            format!("$env:{name}")
        };
        result.candidates.push(Candidate {
            id: format!("environment:{name}"),
            label,
            insert_text: insert,
            kind: CandidateKind::Value,
            source: source.into(),
            description: description.into(),
            ..Default::default()
        });
    }
    if let Some(template) = template {
        // A plain Tab on a name must not turn it into an assignment.
        result
            .candidates
            .insert(usize::from(!result.candidates.is_empty()), template);
    }
    // Consume only an existing part of a name. Leave punctuation, closing
    // quotes, path separators, assignments and later commands untouched.
    let suffix = line.get(cursor..)?;
    let tail = suffix
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .next()?;
    let close = braced && suffix[tail.len()..].starts_with('}');
    let suffix = &suffix[..tail.len() + usize::from(close)];
    result.replace_end += suffix.len();
    ctx.replace_end = result.replace_end;
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        completion::{self, MenuWindow},
        engine::CommandIndex,
        spec_catalog::Catalog,
    };
    use std::{path::Path, sync::Arc};

    fn suggest(input: &str, names: &[String]) -> Completion {
        let cursor = input.find('¦').unwrap_or(input.len());
        let line = input.replace('¦', "");
        let environment = BTreeMap::from([
            ("Path".into(), "private-value".into()),
            ("ProgramFiles(x86)".into(), "private-value".into()),
            ("HIDE}$(code)".into(), "private-value".into()),
            ("BLUEBERRY_TOKEN".into(), "private-value".into()),
            ("自定义".into(), "private-value".into()),
        ]);
        let (base, req) = completion::plan_window(
            &CommandIndex::default(),
            Catalog::builtin(),
            &line,
            cursor,
            Path::new("."),
            None,
            1,
            Arc::new(environment),
            true,
            true,
            &BTreeMap::new(),
            blueberry_cli::Shell::Pwsh,
            MenuWindow {
                environment_history: names,
                ..Default::default()
            },
        );
        let result = completion::merge(base, &req, [None, None], None, 60, &BTreeMap::new());
        for item in &result.candidates {
            assert!(!format!("{item:?}").contains("private-value"));
        }
        result
    }

    #[test]
    fn namespace_is_available_from_dollar_and_in_arguments_without_a_provider() {
        for input in [
            "$",
            "$e",
            "$EN",
            "$EnV",
            "$env:",
            "Write-Host $",
            "git add $env:ht",
            "git status; $",
        ] {
            let result = suggest(input, &[]);
            assert!(!result.pending, "{input}");
            assert!(
                result
                    .candidates
                    .iter()
                    .any(|v| v.insert_text == "$env:HTTP_PROXY"),
                "{input}"
            );
            assert!(!result.candidates.iter().any(
                |v| v.insert_text.contains("HIDE") || v.insert_text.contains("BLUEBERRY_TOKEN")
            ));
            assert!(!result.candidates[0].insert_text.contains('='));
        }
        assert_eq!(
            suggest("$env:pa", &[]).candidates[0].insert_text,
            "$env:Path"
        );
        assert_eq!(
            suggest("$env:自", &[]).candidates[0].insert_text,
            "${env:自定义}"
        );
        assert_eq!(
            suggest("echo ${env:Prog", &[]).candidates[0].insert_text,
            "${env:ProgramFiles(x86)}"
        );
        assert_eq!(
            suggest("$env:Prog", &[]).candidates[0].insert_text,
            "${env:ProgramFiles(x86)}"
        );
    }

    #[test]
    fn edits_keep_quotes_unicode_and_right_hand_text() {
        for (input, expected) in [
            (
                "echo \"😀 中文 $env:Pa¦th\"; git status",
                "echo \"😀 中文 $env:Path\"; git status",
            ),
            ("$env:HT¦='abc'", "$env:HTTP_PROXY='abc'"),
            ("echo ${env:Pa¦th}\\\\x", "echo ${env:Path}\\\\x"),
        ] {
            let result = suggest(input, &[]);
            let mut line = input.replace('¦', "");
            line.replace_range(
                result.replace_start..result.replace_end,
                &result.candidates[0].insert_text,
            );
            assert_eq!(line, expected);
        }
        for line in [
            "echo '$env:Pa",
            "echo # $env:Pa",
            "echo `$env:Pa",
            "echo \"$env:HT",
            "Write-Host $env:HTTP_PROXY",
            "$HOME",
        ] {
            let items = suggest(line, &[]).candidates;
            assert!(
                !items.iter().any(|v| v.id.starts_with("template:")),
                "{line}"
            );
            if line.contains(['\'', '#', '`']) || line == "$HOME" {
                assert!(
                    !items.iter().any(|v| v.id.starts_with("environment:")),
                    "{line}"
                );
            }
        }
    }

    #[test]
    fn proxy_templates_are_explicit_and_only_reuse_a_local_numeric_port() {
        assert_eq!(
            suggest("$env:http_proxy=", &[]).candidates[0].insert_text,
            PROXY_PAIR
        );
        assert_eq!(
            suggest("$env:HTTPS_PROXY=", &[]).candidates[0].insert_text,
            r#"$env:HTTPS_PROXY="http://127.0.0.1:7897""#
        );
        let result = suggest("$env:HTTP_PROXY='http://127.0.0.1:8080'; $env:HT", &[]);
        assert!(
            result
                .candidates
                .iter()
                .any(|v| v.insert_text == r#"$env:HTTPS_PROXY="http://127.0.0.1:8080""#)
        );
        for url in [
            "http://user:secret@127.0.0.1:8080",
            "http://127.0.0.1:65536",
            "https://example.com",
            "http://127.0.0.1:1234/key",
        ] {
            let result = suggest(&format!("$env:HTTP_PROXY='{url}'; $"), &[]);
            assert!(
                !result
                    .candidates
                    .iter()
                    .any(|v| v.id.starts_with("template:"))
            );
        }
    }

    #[test]
    fn psreadline_snapshot_discards_values_and_keeps_private_lines_out_of_search() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.txt");
        std::fs::write(&path,"git status\n$env:OLD='do-not-show'\n $env:SKIP=1\n$env:API_TOKEN=secret\n$env:Old=42\n$env:DEMO = 'abc; $env:DECOY=xyz'\n").unwrap();
        let (commands, _, names) = crate::hub::history_snapshot(50, &[], Some(&path));
        assert!(!blueberry_history::eligible("${env:KEY}=123"));
        assert_eq!(commands, ["git status"]);
        assert_eq!(names, ["DEMO", "Old"]);
        let result = suggest("$", &names);
        assert_eq!(result.candidates[0].insert_text, "$env:DEMO");
        assert!(!format!("{result:?}").contains("do-not-show"));
        assert!(crate::hub::history_snapshot(50, &[], None).2.is_empty());
    }
}
