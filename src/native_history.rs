//! The ranker sees only identifiers already known to the built-in catalog.
//! Never count free arguments, credentials, file names or shell expressions.
use std::collections::BTreeMap;
pub(crate) fn counts<'a>(lines: impl Iterator<Item = &'a str>) -> BTreeMap<String, u64> {
    let catalog = crate::spec_catalog::Catalog::builtin();
    let mut result = BTreeMap::new();
    for line in lines.take(4096) {
        if !blueberry_history::eligible(line)
            || line.contains(['|', ';', '&', '$', '<', '>', '\x60'])
        {
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(root) = words.next() else { continue };
        let Some(mut key) = catalog.canonical_command(root) else {
            continue;
        };
        *result.entry(format!("command:{root}")).or_default() += 1;
        for word in words.take(6) {
            let next = format!("{key} {word}");
            if !catalog.nodes.contains_key(&next) {
                break;
            }
            *result.entry(next.clone()).or_default() += 1;
            key = next;
        }
    }
    result
}
#[cfg(unix)]
pub fn read(sh: blueberry_cli::Shell) -> BTreeMap<String, u64> {
    use blueberry_cli::Shell;
    use std::{
        env, fs,
        io::{Read, Seek, SeekFrom},
        path::PathBuf,
    };
    let Some(home) = env::var_os("HOME").map(PathBuf::from) else {
        return BTreeMap::new();
    };
    let path = if sh == Shell::Fish {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join("fish/fish_history")
    } else {
        env::var_os("HISTFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                home.join(if sh == Shell::Zsh {
                    ".zsh_history"
                } else {
                    ".bash_history"
                })
            })
    };
    if !path.is_absolute() || !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return BTreeMap::new();
    }
    let Ok(mut f) = fs::File::open(path) else {
        return BTreeMap::new();
    };
    let limit = 512 * 1024;
    let start = f.metadata().map_or(0, |m| m.len().saturating_sub(limit));
    let mut data = Vec::new();
    if f.seek(SeekFrom::Start(start)).is_err() || f.take(limit).read_to_end(&mut data).is_err() {
        return BTreeMap::new();
    }
    let text = String::from_utf8_lossy(&data);
    let mut lines = text.lines();
    if start > 0 {
        lines.next();
    }
    counts(lines.rev().filter_map(|s| match sh {
        Shell::Fish => s.strip_prefix("- cmd: "),
        Shell::Zsh if s.starts_with(": ") => s.split_once(';').map(|v| v.1),
        _ => Some(s),
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_lines_are_neither_persisted_nor_used_as_identifiers() {
        let prior = counts(
            [
                "git switch private-topic",
                "git switch other",
                "git status --token=abc",
                "unknownapp x",
                "git merge && exit",
            ]
            .into_iter(),
        );
        assert_eq!(
            prior,
            BTreeMap::from([("command:git".into(), 2), ("git switch".into(), 2)])
        );
        let settings = crate::config::Config::default();
        assert!(!settings.history.use_native());
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("usage.json");
        let learning = crate::ranking::Learning::new(path.clone());
        learning.set_history(prior);
        learning.accepted("command:known", d.path());
        drop(learning);
        let text = std::fs::read_to_string(path).unwrap();
        assert!(
            !text.contains("native") && !text.contains("switch") && !text.contains("private-topic")
        );
    }
}
