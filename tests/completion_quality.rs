//! Offline acceptance set, independent of the generated catalogs and local PATH.
use blueberry::{completion, engine::CommandIndex, sources, spec_catalog::Catalog};
use std::{
    collections::BTreeMap,
    fs,
    path::{MAIN_SEPARATOR, Path},
    sync::Arc,
};

struct Suite<'a> {
    root: &'a Path,
    index: CommandIndex,
    attempted: usize,
    misses: Vec<String>,
    unsafe_edits: Vec<String>,
}

impl Suite<'_> {
    fn check(
        &mut self,
        before: &str,
        typed: &str,
        tail: &str,
        after: &str,
        label: &str,
        replacement: &str,
    ) {
        let line = format!("{before}{typed}{tail}{after}");
        let cursor = before.len() + typed.len();
        let (base, req) = completion::plan(
            &self.index,
            Catalog::builtin(),
            &line,
            cursor,
            self.root,
            None,
            1,
            Arc::default(),
            true,
            false,
            &BTreeMap::new(),
        );
        let updates = sources::collect_once(&req);
        let result = completion::merge(
            base,
            &req,
            [Some(&updates[0]), Some(&updates[1])],
            None,
            100,
            &BTreeMap::new(),
        );
        self.attempted += 1;
        let expected_range = before.len()..cursor + tail.len();
        let range = result.replace_start..result.replace_end;
        if range != expected_range
            || result
                .candidates
                .iter()
                .any(|c| c.insert_text.chars().any(char::is_control))
        {
            self.unsafe_edits.push(format!(
                "{line:?} range {range:?} expected {expected_range:?}"
            ));
        }
        let Some((rank, found)) = result
            .candidates
            .iter()
            .enumerate()
            .find(|(_, c)| c.label == label)
        else {
            self.misses.push(format!("{line:?} missing {label}"));
            return;
        };
        if rank >= 3 {
            self.misses
                .push(format!("{line:?} {label} at {}", rank + 1));
        }
        let mut edited = line.clone();
        edited.replace_range(range, &found.insert_text);
        if edited != format!("{before}{replacement}{after}") {
            self.unsafe_edits.push(format!(
                "{line:?} => {edited:?}, expected token {replacement:?}"
            ));
        }
    }

    fn finish(&mut self, group: &str, expected: usize) {
        assert_eq!(self.attempted, expected, "{group}");
        let hits = self.attempted - self.misses.len();
        eprintln!(
            "{group} {hits}/{expected} top 3 {:?} {:?}",
            self.misses, self.unsafe_edits
        );
        assert!(
            self.unsafe_edits.is_empty() && hits * 100 >= self.attempted * 95,
            "{group}"
        );
        self.misses.clear();
        self.attempted = 0;
    }
}

#[test]
fn ranked_commands_and_middle_edits() {
    check_commands(
        include_str!("fixtures/completion-quality.txt"),
        &["[Git]", "[PowerShell]", "[Cargo]", "[Node]", "[Python]"],
        50,
    );
}

#[test]
fn modules_environments_and_ros_in_powershell_pipelines() {
    check_commands(
        include_str!("fixtures/modules-quality.txt"),
        &["[Python modules]", "[Conda]", "[ROS 2]"],
        40,
    );
}

fn check_commands(cases: &str, expected_groups: &[&str], attempts: usize) {
    let dir = tempfile::tempdir().unwrap();
    let mut suite = Suite {
        root: dir.path(),
        index: CommandIndex::default(),
        attempted: 0,
        misses: vec![],
        unsafe_edits: vec![],
    };
    let mut groups = vec![];
    for line in cases.lines().filter(|l| !l.is_empty()) {
        if line.starts_with('[') {
            if let Some(&last) = groups.last() {
                suite.finish(last, attempts);
            }
            groups.push(line);
            continue;
        }
        let (input, label) = line.split_once('|').unwrap();
        let before = &input[..=input.rfind(' ').unwrap()];
        let typed = &input[before.len()..];
        suite.check(before, typed, "", "", label, label);
        // Paste into an existing pipeline. The last character of the same
        // token is still to the right of the caret and must occur only once.
        suite.check(
            &format!("echo 中文; {before}"),
            typed,
            &label[label.len() - 1..],
            " | Out-String",
            label,
            label,
        );
    }
    suite.finish(groups.last().unwrap(), attempts);
    assert_eq!(groups, expected_groups);
}

#[test]
fn literal_paths_and_quoting() {
    let dir = tempfile::tempdir().unwrap();
    let mut suite = Suite {
        root: dir.path(),
        index: CommandIndex::default(),
        attempted: 0,
        misses: vec![],
        unsafe_edits: vec![],
    };
    let files = [
        ("中文", "中文 文档.txt"),
        ("rés", "résumé.md"),
        ("note", "note's file.txt"),
        ("money", "money$HOME.txt"),
        ("cmd", "cmd;echo.txt"),
        ("sym", "sym&bol.txt"),
        ("表情", "表情😀.log"),
        ("two", "two words.txt"),
        ("配置", "配置.toml"),
        ("tree", "tree.json"),
    ];
    for (prefix, label) in files {
        fs::write(dir.path().join(label), "").unwrap();
        fs::create_dir(dir.path().join(format!("{prefix}-dir"))).unwrap();
    }
    for (prefix, label) in files {
        let single = format!("'{}'", label.replace('\'', "''"));
        let double = format!("\"{}\"", label.replace('$', "\u{0060}$"));
        suite.check(
            "Get-ChildItem ",
            &format!("'{prefix}"),
            "",
            "",
            label,
            &single,
        );
        suite.check(
            "Get-ChildItem ",
            &format!("\"{prefix}"),
            "",
            "",
            label,
            &double,
        );
        suite.check(
            "Get-ChildItem -LiteralPath ",
            &format!("'{prefix}"),
            "'",
            " -Force",
            label,
            &single,
        );
        for cmd in ["cd ", "Set-Location "] {
            suite.check(
                cmd,
                prefix,
                "",
                "",
                &format!("{prefix}-dir"),
                &format!("{prefix}-dir{MAIN_SEPARATOR}"),
            );
        }
    }
    suite.finish("Paths", 50);
}
