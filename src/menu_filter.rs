//! Explicit menu filtering. Never interprets wildcards on the user's command line.
use crate::{
    command::TextEdit,
    model::{Candidate, CandidateKind, Completion, Replacement},
};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default, Clone)]
pub struct Filter {
    pub text: String,
    cursor: usize,
    marked: BTreeSet<String>,
}
impl Filter {
    pub fn input(&mut self, key: &str) -> bool {
        let before = self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |p| p.0);
        let after = self.cursor
            + self.text[self.cursor..]
                .graphemes(true)
                .next()
                .map_or(0, str::len);
        match key {
            "home" => self.cursor = 0,
            "end" => self.cursor = self.text.len(),
            "left" => self.cursor = before,
            "right" => self.cursor = after,
            "clear" => {
                self.text.clear();
                self.cursor = 0;
            }
            "delete" => {
                self.text.replace_range(before..self.cursor, "");
                self.cursor = before;
            }
            "delete_right" => self.text.replace_range(self.cursor..after, ""),
            _ => {
                let Some(s) = key.strip_prefix("type:") else {
                    return false;
                };
                if self.text.len() + s.len() > 1024 || s.chars().any(char::is_control) {
                    return false;
                }
                self.text.insert_str(self.cursor, s);
                self.cursor += s.len();
            }
        }
        true
    }
    pub fn caption(&self) -> String {
        let mut s = self.text.clone();
        s.insert(self.cursor, '│');
        if self.marked.is_empty() {
            format!("筛选  {s}")
        } else {
            format!("筛选  {s}  ·  已选 {}", self.marked.len())
        }
    }
    pub fn toggle(&mut self, row: &Candidate, line: &str) -> Result<()> {
        if self.marked.remove(row.identity()) {
            return Ok(());
        }
        ensure!(joiner(line, row).is_some(), "此参数只接受一个值");
        ensure!(self.marked.len() < 64, "每次最多选择 64 项");
        self.marked.insert(row.identity().to_owned());
        Ok(())
    }
    pub fn apply(&self, original: &Completion, line: &str) -> Completion {
        let command = line.split_whitespace().next().unwrap_or_default();
        let q = Pattern::compile(&self.text);
        let mut rows = original.clone();
        if !self.text.is_empty() {
            rows.candidates.retain(|c| {
                q.matches(&c.label)
                    || q.matches(&c.description)
                    || (!self.text.starts_with('^')
                        && !self.text.contains('*')
                        && (crate::ranking::match_class(&c.label, &self.text, true) == Some(3)
                            || (c.kind == CandidateKind::Subcommand && {
                                let id = format!("{}-{}", command, c.label);
                                blueberry_guide::terms(&id).iter().any(|t| q.matches(t))
                                    || blueberry_guide::PRESETS.iter().any(|p| {
                                        p.tokens.first().copied() == Some(command)
                                            && p.tokens.get(1).copied() == Some(c.label.as_str())
                                            && p.terms.iter().any(|t| q.matches(t))
                                    })
                            })))
            });
        }
        for row in &mut rows.candidates {
            if self.marked.contains(row.identity()) {
                row.id = row.identity().to_owned();
                row.label.insert_str(0, "✓ ");
            }
        }
        rows
    }
    pub fn preview(
        &self,
        all: &Completion,
        line: &str,
        focused: Option<&Candidate>,
        append: bool,
    ) -> Option<String> {
        let edit = self.edit(all, line, focused, append).ok()?;
        edit.apply(line).ok()
    }
    pub fn marked(&self) -> bool {
        !self.marked.is_empty()
    }
    pub fn edit(
        &self,
        all: &Completion,
        line: &str,
        focused: Option<&Candidate>,
        append: bool,
    ) -> Result<TextEdit> {
        let rows: Vec<_> = if self.marked() {
            all.candidates
                .iter()
                .filter(|c| self.marked.contains(c.identity()))
                .collect()
        } else {
            vec![focused.context("请选择候选")?]
        };
        ensure!(
            !rows.is_empty() && (!self.marked() || self.marked.len() == rows.len()),
            "候选已变更"
        );
        let range = |c: &Candidate| {
            c.replacement.unwrap_or(Replacement {
                start: all.replace_start,
                end: all.replace_end,
            })
        };
        let target = range(rows[0]);
        ensure!(line.get(target.start..target.end).is_some(), "无效替换区间");
        let join = if rows.len() > 1 {
            joiner(&line[..target.start], rows[0]).context("此参数不支持多选")?
        } else {
            " "
        };
        let mut text = String::new();
        for (i, row) in rows.iter().enumerate() {
            ensure!(
                range(row) == target
                    && !row.insert_text.is_empty()
                    && !row.insert_text.chars().any(char::is_control),
                "无法合并这些候选"
            );
            if i > 0 {
                ensure!(
                    joiner(&line[..target.start], row) == Some(join),
                    "参数类型不兼容"
                );
                text.push_str(join);
            }
            text.push_str(&row.insert_text);
        }
        if append
            && target.end == line.len()
            && rows.last().is_some_and(|v| v.append_space)
            && !text.ends_with(' ')
        {
            text.push(' ');
        }
        Ok(TextEdit {
            range: target,
            text,
        })
    }
}

fn joiner(line: &str, c: &Candidate) -> Option<&'static str> {
    let words = line.split_whitespace().collect::<Vec<_>>();
    let command = words.first().copied()?;
    let action = words.get(1).copied().unwrap_or("");
    if command == "cargo" && matches!(c.kind, CandidateKind::Value) {
        if matches!(words.last(), Some(&"--features" | &"-F"))
            || words.last().is_some_and(|v| v.starts_with("--features="))
        {
            return Some(",");
        }
        if words.last() == Some(&"-p") {
            return Some(" -p ");
        }
        if words.last() == Some(&"--package") {
            return Some(" --package ");
        }
    }
    if matches!(c.kind, CandidateKind::File | CandidateKind::Directory)
        && (matches!(
            command,
            "cat" | "ls" | "du" | "wc" | "stat" | "echo" | "bat" | "Get-Content" | "Get-Item"
        ) || command == "git"
            && matches!(action, "add" | "restore" | "diff" | "reset" | "log" | "rm"))
        || c.kind == CandidateKind::Value
            && command == "git"
            && matches!(action, "diff" | "log" | "show" | "merge" | "branch")
        || c.kind == CandidateKind::Value
            && command == "docker"
            && action == "compose"
            && words
                .iter()
                .any(|s| matches!(*s, "up" | "stop" | "restart" | "logs"))
    {
        return Some(" ");
    }
    None
}

enum Pattern {
    Chain { start: bool, parts: Vec<String> },
    Subsequence(String),
}
impl Pattern {
    fn compile(q: &str) -> Self {
        let q = q.to_lowercase();
        if q.starts_with('*') && !q.starts_with("**") {
            return Self::Subsequence(q[1..].replace("**", "*"));
        }
        let start = q.starts_with('^');
        let mut it = q
            .trim_start_matches(if start { '^' } else { '\0' })
            .chars()
            .peekable();
        let mut parts = vec![String::new()];
        while let Some(c) = it.next() {
            if c == '*' {
                if it.peek() == Some(&'*') {
                    it.next();
                } else {
                    parts.push(String::new());
                    continue;
                }
            }
            parts.last_mut().unwrap().push(c);
        }
        Self::Chain { start, parts }
    }
    fn matches(&self, value: &str) -> bool {
        let s = value.to_lowercase();
        match self {
            Self::Subsequence(q) => {
                let mut it = s.chars();
                q.chars().all(|c| it.any(|v| v == c))
            }
            Self::Chain { start, parts } => {
                let mut rest = s.as_str();
                for (i, part) in parts.iter().enumerate() {
                    let Some(pos) = rest.find(part) else {
                        return false;
                    };
                    if i == 0 && *start && pos > 0 {
                        return false;
                    }
                    rest = &rest[pos + part.len()..];
                }
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_pattern_and_grapheme_caret() {
        for (q, s, yes) in [
            ("co", "VSCode", true),
            ("a*d", "add", true),
            ("^add", "git add", false),
            ("*vsc", "Visual Studio Code", true),
            ("a**b", "a*b", true),
            ("a?b", "axb", false),
            ("中文", "查中文命令", true),
        ] {
            assert_eq!(Pattern::compile(q).matches(s), yes, "{q} {s}");
        }
        let mut f = Filter::default();
        for k in ["type:中👩‍💻文", "left", "delete", "type:间"] {
            f.input(k);
        }
        assert_eq!(f.text, "中间文");
    }
    #[test]
    fn multiple_edits_keep_quotes_and_do_not_cross_replacement_spans() {
        let mut c = Completion {
            replace_start: 8,
            replace_end: 8,
            ..Default::default()
        };
        for v in ["'a file'", "b"] {
            c.candidates.push(Candidate {
                id: v.into(),
                label: v.into(),
                insert_text: v.into(),
                kind: CandidateKind::File,
                ..Default::default()
            });
        }
        let mut f = Filter::default();
        for r in &c.candidates {
            f.toggle(r, "git add ").unwrap();
        }
        f.input("type:b");
        let e = f.edit(&c, "git add  | cat", None, true).unwrap();
        assert_eq!(
            e.apply("git add  | cat").unwrap(),
            "git add 'a file' b | cat"
        );
        c.candidates[1].replacement = Some(Replacement { start: 2, end: 4 });
        assert!(f.edit(&c, "git add ", None, true).is_err());
        assert!(Filter::default().toggle(&c.candidates[0], "cd ").is_err());
    }
}
