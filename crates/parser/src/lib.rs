//! Buffer offsets in this crate are UTF-8 byte positions, never screen columns.
use blueberry_core::model::{self, InputContext};
pub mod invocation;
pub mod posix;

/// Peel known command wrappers without expanding variables or running their targets.
/// Unknown flags are ambiguous. Keep the wrapper as the active command in that case.
pub fn nested(mut ctx: InputContext) -> InputContext {
    for _ in 0..8 {
        if ctx.command_position || ctx.suppressed {
            break;
        }
        let wrapper = ctx.command.as_str();
        if !matches!(
            wrapper,
            "sudo" | "env" | "time" | "command" | "exec" | "nohup" | "nice" | "npx" | "xargs"
        ) {
            break;
        }
        let mut index = 0;
        while let Some(s) = ctx.arguments.get(index) {
            if s == "--" {
                index += 1;
                break;
            }
            if wrapper == "env"
                && s.split_once('=').is_some_and(|(name, _)| {
                    !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                })
            {
                index += 1;
                continue;
            }
            if !s.starts_with('-') {
                break;
            }
            let (flag, attached) = s
                .split_once('=')
                .map_or((s.as_str(), false), |(name, _)| (name, true));
            let takes_value = match (wrapper, flag) {
                ("sudo", "-u" | "-g" | "--user" | "--group" | "-h" | "--host")
                | ("npx", "-p" | "--package")
                | ("env", "-u" | "--unset")
                | ("nice", "-n" | "--adjustment")
                | ("xargs", "-n" | "-I" | "-P") => true,
                ("sudo", "-E" | "-H" | "-n" | "-k" | "--preserve-env")
                | ("npx", "-y" | "--yes" | "--no-install")
                | ("env", "-i" | "--ignore-environment")
                | ("command", "-p")
                | ("time", "-p")
                | ("xargs", "-0" | "-r") => false,
                _ => return ctx,
            };
            index += 1 + usize::from(takes_value && !attached);
            if index > ctx.arguments.len() {
                return ctx;
            }
        }
        if index == ctx.arguments.len() {
            if ctx.prefix.starts_with('-') || wrapper == "env" && ctx.prefix.contains('=') {
                break;
            }
            ctx.command_position = true;
            ctx.command.clear();
            ctx.arguments.clear();
            break;
        }
        let command = ctx.arguments[index].clone();
        ctx.arguments.drain(..=index);
        ctx.command = command;
    }
    ctx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrappers_respect_flag_values() {
        let ctx = |args: &[&str]| {
            nested(InputContext {
                command: "sudo".into(),
                arguments: args.iter().map(|s| s.to_string()).collect(),
                prefix: "--on".into(),
                ..Default::default()
            })
        };
        let r = ctx(&["-u", "user", "env", "LANG=C", "git", "log"]);
        assert_eq!(r.command, "git");
        assert_eq!(r.arguments, ["log"]);
        assert_eq!(ctx(&["-u"]).command, "sudo");
        assert_eq!(ctx(&["--unknown", "git"]).command, "sudo");
    }
}

pub mod unix_line;
