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

pub fn description(id: &str) -> Option<&'static str> {
    COMMANDS.get(id).copied()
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
pub fn localize(row: &mut Candidate) {
    if row.description_source != "user"
        && !row.source.to_ascii_lowercase().ends_with(".toml")
        && !row.id.starts_with("editor:")
        && !row.id.starts_with("inspect:")
        && !row.id.starts_with("hub:")
        && row.id != "fix:manual"
    {
        if let Some(s) = description(&row.id) {
            row.description = s.into();
            row.language = "en".into();
        } else if let Some(s) = UI.get(row.description.as_str()) {
            row.description = (*s).into();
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
