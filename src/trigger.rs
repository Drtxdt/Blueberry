//! Fast default path. Custom trigger filters only apply to automatic requests.
use crate::config::{Config, TriggerConfig, TriggerOverride};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Decision {
    pub show: bool,
    pub delay: Duration,
}

pub(crate) fn policy(config: &Config, line: &str, cursor: usize, explicit: bool) -> Decision {
    if explicit {
        return Decision {
            show: true,
            delay: Duration::ZERO,
        };
    }
    if !config.completion.auto_trigger || line.trim().is_empty() {
        return Decision::default();
    }
    let base = &config.trigger;
    if base.vscode_light
        && std::env::var("TERM_PROGRAM").is_ok_and(|s| s.eq_ignore_ascii_case("vscode"))
    {
        return Decision::default();
    }
    if base == &TriggerConfig::default() && config.tools.values().all(|v| v.trigger.is_none()) {
        return Decision {
            show: true,
            delay: Duration::ZERO,
        };
    }
    let prefix = line.get(..cursor).unwrap_or("");
    let tokens = crate::engine::lex_line(prefix);
    let start = tokens
        .iter()
        .rposition(|t| t.separator)
        .map_or(0, |i| i + 1);
    let segment = &tokens[start..];
    let tool = segment.first().map_or("", |t| t.raw.as_str());
    let opt = config
        .tools
        .get(tool)
        .and_then(|v| v.trigger.as_ref())
        .cloned()
        .unwrap_or_default();
    decide(
        base,
        &opt,
        prefix,
        segment
            .last()
            .filter(|v| v.end == cursor)
            .map_or("", |t| t.raw.as_str()),
        segment.len() <= 1 && !prefix.ends_with(char::is_whitespace),
    )
}
fn decide(
    base: &TriggerConfig,
    opt: &TriggerOverride,
    prefix: &str,
    token: &str,
    command: bool,
) -> Decision {
    let token = token.trim_start_matches(['\'', '"']);
    let enabled = if token.starts_with('$') {
        opt.environment.unwrap_or(base.environment)
    } else if token.starts_with('-') {
        opt.option.unwrap_or(base.option)
    } else if token.contains(['/', '\\']) || token.starts_with(['.', '~']) {
        opt.path.unwrap_or(base.path)
    } else if command {
        opt.command.unwrap_or(base.command)
    } else {
        opt.subcommand.unwrap_or(base.subcommand)
    };
    let triggers = opt.characters.as_ref().unwrap_or(&base.characters);
    let forced = prefix
        .chars()
        .next_back()
        .is_some_and(|c| triggers.contains(c));
    let min = opt.min_chars.unwrap_or(base.min_chars);
    Decision {
        show: enabled && (forced || min == 0 || token.chars().count() >= min),
        delay: Duration::from_millis(opt.delay_ms.unwrap_or(base.delay_ms)),
    }
}
pub(crate) fn history(config: &Config, tool: &str) -> bool {
    config
        .tools
        .get(tool)
        .and_then(|v| v.trigger.as_ref())
        .and_then(|x| x.history)
        .unwrap_or(config.trigger.history)
}
#[test]
fn category_overrides_are_opt_in_and_manual_always_wins() {
    let c: Config = toml::from_str(
        r#"
[trigger]
command=false
path=false
option=false
environment=false
history=false
min_chars=2
characters=" "
delay_ms=35
[tools.git.trigger]
option=true
delay_ms=7
"#,
    )
    .unwrap();
    c.validate().unwrap();
    for s in [
        "gi",
        "cargo --help",
        "git b",
        "$env:HOME",
        "cd .\\dir",
        "git status | git -",
    ] {
        assert!(!policy(&c, s, s.len(), false).show, "{s}");
        assert!(policy(&c, s, s.len(), true).show);
    }
    for s in ["git ", "git br", "git --", "git status | git --"] {
        let d = policy(&c, s, s.len(), false);
        assert!(d.show, "{s}");
        assert_eq!(d.delay.as_millis(), 7);
    }
    assert!(!history(&c, "git"));
    assert!(policy(&Config::default(), "g", 1, false).show);
}
