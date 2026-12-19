//! Presentation only. Identity, the live buffer, insertion text, descriptions
//! from users and command previews must stay byte-for-byte intact.
use crate::model::Candidate;
use std::{borrow::Cow, collections::HashMap, sync::LazyLock};

type Table = HashMap<&'static str, &'static str>;
fn table(raw: &'static str) -> Table {
    raw.lines().filter_map(|l| l.split_once('\t')).collect()
}
static UI: LazyLock<Table> = LazyLock::new(|| table(include_str!("../../../specs/ui.en.tsv")));
static COMMANDS: LazyLock<Table> =
    LazyLock::new(|| table(include_str!("../../../specs/commands.en.tsv")));

static PHRASES: LazyLock<Table> =
    LazyLock::new(|| table(include_str!("../../../specs/phrases.en.tsv")));
static DETAILS: LazyLock<Table> =
    LazyLock::new(|| table(include_str!("../../../specs/details.en.tsv")));

pub fn description(id: &str) -> Option<&'static str> {
    COMMANDS.get(id).copied()
}
/// Only call for bundled specs. The same text in a user-defined label is literal.
pub fn builtin_description(id: &str, original: &str) -> Option<&'static str> {
    PHRASES.get(original).copied().or_else(|| description(id))
}

pub fn term(s: &str) -> &str {
    UI.get(s).copied().unwrap_or(s)
}
fn part(s: &str) -> String {
    if let Some(v) = UI.get(s) {
        return (*v).into();
    }
    // The tail of a hint may be a literal query or pasted diagnostic.
    if let Some((key, input)) = s.split_once("  ")
        && key.starts_with("Esc ")
    {
        return format!("{}  {input}", part(key));
    }
    for (prefix, en) in [
        ("筛选  ", "Filter  "),
        ("已选 ", "Marked "),
        ("填写参数：", "Argument: "),
        ("参数 ", "Argument "),
        ("当前值：", "Current: "),
        ("当前规格未识别 ", "Unknown option: "),
        ("缺少", "Missing "),
        ("预览  ", "Preview  "),
        ("示例：", "Example: "),
        ("示例  ", "Example  "),
        ("来源：", "Source: "),
        ("说明来源：", "Description: "),
        ("搜索：", "Search: "),
        ("别名目标：", "Alias: "),
        ("命令  ", "Command  "),
        ("继续填写", "Fill in "),
        ("可选 ", "Choices: "),
        ("关键词  ", "Keywords  "),
        ("格式：", "Usage: "),
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return format!("{en}{}", term(rest));
        }
    }
    if let Some((key, v)) = s.rsplit_once(' ')
        && UI.contains_key(v)
    {
        return format!("{key} {}", term(v));
    }
    if let Some((k, v)) = s.split_once('：')
        && UI.contains_key(k)
    {
        return format!("{}: {}", term(k), term(v));
    }
    s.to_owned()
}
pub fn text(english: bool, s: &str) -> Cow<'_, str> {
    if !english || s.is_ascii() {
        return Cow::Borrowed(s);
    }
    if let Some(v) = UI.get(s) {
        return Cow::Borrowed(*v);
    }
    Cow::Owned(
        s.split('\n')
            .map(|line| line.split(" · ").map(part).collect::<Vec<_>>().join(" · "))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}
// A built-in detail is often just its short description plus a full stop.
// Separate generated prose from flags, examples, alias targets and local help.
fn detail(row: &Candidate, translated: &str) -> String {
    let mut result = String::with_capacity(row.detail.len());
    let mut examples = false;
    for (index, line) in row.detail.split('\n').enumerate() {
        if index != 0 {
            result.push('\n');
        }
        if examples || line.is_empty() {
            result.push_str(line);
        } else if let Some(value) = line.strip_prefix("示例：") {
            result.push_str("Example:");
            if value.is_empty() {
                examples = true;
            } else {
                result.push(' ');
                result.push_str(value);
            }
        } else if let Some(value) = line.strip_prefix("格式：") {
            result.push_str("Usage: ");
            result.push_str(value);
        } else if let Some(value) = line.strip_prefix("别名目标：") {
            result.push_str("Alias: ");
            result.push_str(value);
        } else if let Some(value) = line.strip_prefix("本机帮助：") {
            result.push_str("Local help: ");
            result.push_str(value);
        } else if line.trim_end_matches('。') == row.description.trim_end_matches('。') {
            result.push_str(translated);
        } else if let Some(note) = line
            .strip_prefix(row.description.trim_end_matches('。'))
            .and_then(|rest| rest.strip_prefix('。'))
            .and_then(|suffix| DETAILS.get(suffix))
        {
            result.push_str(translated);
            result.push('\n');
            result.push_str(note);
        } else {
            result.push_str(DETAILS.get(line).copied().unwrap_or(line));
        }
    }
    result
}

fn localized_summary(row: &Candidate) -> Option<&'static str> {
    if row.id.starts_with("command:") && row.description_source == "builtin" {
        let name = row
            .detail
            .strip_prefix("别名目标：")
            .and_then(|s| s.lines().next())
            .or_else(|| row.id.strip_prefix("command:"))?;
        if let Some(summary) =
            builtin_description(name.strip_suffix(".exe").unwrap_or(name), &row.description)
        {
            return Some(summary);
        }
    }
    if row.source == "builtin" {
        return builtin_description(&row.id, &row.description);
    }
    description(&row.id).or_else(|| UI.get(row.description.as_str()).copied())
}

pub fn localize(row: &mut Candidate) {
    if row.description_source != "user"
        && !row.description_source.ends_with(".toml")
        && !row.source.to_ascii_lowercase().ends_with(".toml")
        && !row.id.starts_with("editor:")
        && !row.id.starts_with("inspect:")
        && !row.id.starts_with("hub:")
        && row.id != "fix:manual"
    {
        let summary = localized_summary(row);
        if !row.detail.is_empty() {
            if row.source == "builtin" || row.description_source == "builtin" {
                row.detail = detail(row, summary.unwrap_or(&row.description));
            } else if row.kind == crate::model::CandidateKind::Alias
                && let Some(name) = row.detail.strip_prefix("别名目标：")
            {
                row.detail = format!("Alias: {name}");
            }
        }
        if let Some(s) = summary {
            row.description = s.into();
            row.language = "en".into();
        }
    }
    if matches!(
        row.id.as_str(),
        "editor:start" | "inspect:start" | "fix:start" | "fix:manual"
    ) {
        row.label = text(true, &row.label).into_owned();
    }
    row.match_reason = text(true, &row.match_reason).into_owned();
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    #[test]
    fn details_translate_only_generated_prose() {
        let mut row = Candidate {
            id: "git switch -q".into(),
            description: "隐藏进度报告".into(),
            source: "builtin".into(),
            detail: "隐藏进度报告。\n格式：-q\n示例：git switch 工作台\n本机帮助：工作台".into(),
            ..Default::default()
        };
        let original = row.clone();
        localize(&mut row);
        assert_eq!(
            row.detail,
            format!(
                "{}\nUsage: -q\nExample: git switch 工作台\nLocal help: 工作台",
                row.description
            )
        );
        for source in ["user", "personal.toml"] {
            let mut personal = original.clone();
            personal.description_source = source.into();
            localize(&mut personal);
            assert_eq!(personal.description, original.description);
            assert_eq!(personal.detail, original.detail);
        }
        assert_eq!(
            builtin_description("winget search", "搜索软件包"),
            Some("Search packages")
        );
    }
    #[test]
    fn locale_and_tool_overrides_keep_user_values_and_fallbacks() {
        let config: Config =
            toml::from_str("[ui]\nlanguage='en-US'\n[tools.git]\nlanguage='zh-CN'").unwrap();
        assert!(config.english("cargo test") && !config.english("git log"));
        assert!(toml::from_str::<Config>("[ui]\nlanguage='unsupported'").is_err());
        assert_eq!(term("unknown"), "unknown");
        assert_eq!(
            text(true, "工作台 · Enter 确认"),
            "Workbench · Enter Confirm"
        );
        let mut c = Candidate {
            id: "git switch".into(),
            label: "工作台".into(),
            insert_text: "原文 x".into(),
            description: "自定义".into(),
            description_source: "user".into(),
            ..Default::default()
        };
        localize(&mut c);
        assert_eq!(c.description, "自定义");
        c.description_source = "builtin".into();
        localize(&mut c);
        assert_eq!(c.description, "Switch branches");
        assert_eq!(c.insert_text, "原文 x");
        assert_eq!(c.label, "工作台");
        for (src, dict) in [
            (include_str!("../../../specs/phrases.en.tsv"), &*PHRASES),
            (include_str!("../../../specs/details.en.tsv"), &*DETAILS),
            (include_str!("../../../specs/ui.en.tsv"), &*UI),
            (include_str!("../../../specs/commands.en.tsv"), &*COMMANDS),
        ] {
            assert_eq!(src.lines().count(), dict.len());
            assert!(
                dict.iter().all(|(a, b)| !a.is_empty()
                    && !b.is_empty()
                    && !b.chars().any(char::is_control))
            );
        }
    }
}
